//! Signed native plans and the existing project-configured Python backend. The default
//! per-component resolver is deliberately more permissive (e.g. no VAD).
use super::*;
use crate::speech::Profiles;
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::Instant,
};

const TRUSTED: &[u8] = include_bytes!("../components-public.pem");
fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
pub(super) const CHOICE: &str = "native-profile";
const SLOTS: [&str; 5] = ["runtime", "sensevoice", "align", "vad", "punctuate"];
const META: [&str; 3] = ["manifest.json", "signature", "public.pem"];

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Provider {
    // The signed v1 speech format predates the provider field.
    #[default]
    OnnxCpu,
}
impl Provider {
    fn parse(manifest: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Header {
            #[serde(default)]
            provider: Provider,
        }
        serde_json::from_slice::<Header>(manifest)
            .ok()
            .map(|header| header.provider)
    }
    fn key(self) -> &'static str {
        match self {
            Self::OnnxCpu => "onnx-cpu",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::OnnxCpu => "原生 ONNX · CPU",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Layout([Option<PathBuf>; 5]);

impl Layout {
    fn managed(dir: &Path) -> Self {
        Self(SLOTS.map(|id| {
            let path = models::folder(dir, id)?;
            names(id)
                .ok()?
                .iter()
                .all(|n| path.join(n).is_file())
                .then_some(path)
        }))
    }

    fn standalone(&self, path: PathBuf) -> Self {
        Self(std::array::from_fn(|i| {
            if i == 4 {
                self.0[i].clone()
            } else {
                Some(path.clone())
            }
        }))
    }

    fn slots(&self) -> impl Iterator<Item = (&'static str, &Path)> {
        SLOTS
            .into_iter()
            .zip(&self.0)
            .filter_map(|(id, path)| Some((id, path.as_deref()?)))
    }

    // Include the actual paths, metadata of every consumed file (including
    // optional models), and directory changes. Never hash weights per request.
    fn stamp(&self) -> String {
        let mut hash = Sha256::new();
        for (id, dir) in self.slots() {
            hash.update(id);
            hash.update(dir.as_os_str().as_encoded_bytes());
            for path in std::iter::once(dir.to_owned())
                .chain(META.iter().chain(names(id).unwrap()).map(|s| dir.join(s)))
            {
                if let Ok(m) = fs::symlink_metadata(path) {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        for n in [
                            m.dev(),
                            m.ino(),
                            m.len(),
                            m.mode() as u64,
                            m.mtime() as u64,
                            m.mtime_nsec() as u64,
                            m.ctime() as u64,
                            m.ctime_nsec() as u64,
                        ] {
                            hash.update(n.to_le_bytes());
                        }
                    }
                    #[cfg(not(unix))]
                    hash.update(format!("{:?}-{}", m.modified(), m.len()));
                } else {
                    hash.update([0]);
                }
            }
        }
        hex(hash.finalize())
    }

    // Descriptor is not authorization: only verify() can admit an alternative.
    // Reading the active manifests also permits honest attribution of individually
    // updated components; never infer a running model from the saved preference.
    fn descriptor(&self, managed: bool) -> Option<Descriptor> {
        let mut hash = Sha256::new();
        let mut worker = String::new();
        let mut version = String::new();
        let mut provider = None;
        hash.update(std::env::consts::ARCH);
        for (id, dir) in self.slots().filter(|(id, _)| *id != "punctuate") {
            let path = dir.join("manifest.json");
            if !fs::symlink_metadata(&path)
                .ok()
                .is_some_and(|m| m.is_file() && m.len() <= 65536)
                || !fs::symlink_metadata(dir).ok()?.is_dir()
            {
                return None;
            }
            let bytes = fs::read(path).ok()?;
            let manifest: Package = serde_json::from_slice(&bytes).ok()?;
            if id == "runtime" {
                let engine = Provider::parse(&bytes)?;
                hash.update(engine.key());
                provider = Some(engine);
                version = semver::Version::parse(&manifest.version).ok()?.to_string();
            }
            for n in names(id).ok()? {
                let entry = manifest.files.iter().find(|e| e.name == *n)?;
                if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|c| c.is_ascii_hexdigit())
                {
                    return None;
                }
                hash.update(entry.sha256.as_bytes());
                if *n == "podcast-speech" {
                    worker = entry.sha256[..8].into();
                }
            }
        }
        Some(Descriptor {
            id: hex(hash.finalize()),
            name: provider?.name(),
            worker,
            version,
            managed,
            punctuation: self.0[4].is_some(),
        })
    }

    fn route(self) -> Option<Route> {
        self.0[0].as_ref()?;
        let stamp = self.stamp();
        static LABELS: Mutex<VecDeque<(String, Arc<str>)>> = Mutex::new(VecDeque::new());
        let cached = LABELS.lock().ok().and_then(|cache| {
            cache
                .iter()
                .find(|(k, _)| k == &stamp)
                .map(|(_, v)| v.clone())
        });
        let identity = cached.unwrap_or_else(|| {
            let label = match self.descriptor(false) {
                Some(d) => format!(
                    "{} · {} · 方案 {} · worker {}",
                    d.name,
                    d.version,
                    &d.id[..8],
                    d.worker
                ),
                None => "原生 ONNX · 自动".into(),
            };
            let identity: Arc<str> = format!("{label} · 配置 {}", &stamp[..12]).into();
            if let Ok(mut cache) = LABELS.lock() {
                if cache.len() >= 16 {
                    cache.pop_front();
                }
                cache.push_back((stamp, identity.clone()));
            }
            identity
        });
        let [runtime, sensevoice, align, vad, punctuate] = self.0;
        Some(Route {
            runtime: runtime?,
            sensevoice,
            align,
            vad,
            punctuate,
            identity,
        })
    }
}

#[derive(Clone)]
pub(crate) struct Route {
    pub runtime: PathBuf,
    pub sensevoice: Option<PathBuf>,
    pub align: Option<PathBuf>,
    pub vad: Option<PathBuf>,
    pub punctuate: Option<PathBuf>,
    pub identity: Arc<str>,
}

#[derive(Clone, Serialize)]
struct Descriptor {
    id: String,
    name: &'static str,
    version: String,
    worker: String,
    managed: bool,
    punctuation: bool,
}

fn probe(runtime: &Path, mode: &str, model: &Path) -> Result<()> {
    let mut child = Command::new(runtime.join("podcast-speech"))
        .arg(mode)
        .arg(model)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(io)?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => {
                return if exit.success() {
                    Ok(())
                } else {
                    Err(invalid())
                };
            }
            Ok(None) if start.elapsed() < Duration::from_secs(15) => {
                std::thread::sleep(Duration::from_millis(15))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(invalid());
            }
        }
    }
}

// Every split slot must belong to the *same* signed release. Only a fully
// verified layout reaches the loader, including the optional punctuation mode.
fn verify(layout: &Layout, trusted: &[u8], stamp: &str) -> Result<()> {
    let runtime = layout.0[0].as_deref().ok_or_else(invalid)?;
    let mut common = None;
    let dirs: BTreeSet<_> = layout.slots().map(|(_, d)| d).collect();
    for dir in dirs {
        if dir.canonicalize().map_err(io)? != dir {
            return Err(invalid());
        }
        let mut allowed = BTreeSet::from(META);
        for (id, _) in layout.slots().filter(|(_, d)| *d == dir) {
            allowed.extend(names(id)?);
        }
        for entry in fs::read_dir(dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            if !entry.file_type().map_err(io)?.is_file()
                || !allowed.remove(entry.file_name().to_str().ok_or_else(invalid)?)
            {
                return Err(invalid());
            }
        }
        if !allowed.is_empty() {
            return Err(invalid());
        }
        let all = layout.0[..4].iter().all(|p| p.as_deref() == Some(dir));
        for (slot, _) in layout.slots().filter(|(_, d)| *d == dir) {
            let id = if all { "speech" } else { slot };
            let pkg = verified_package(id, dir, trusted)?;
            if !pkg
                .files
                .iter()
                .map(|e| e.name.as_str())
                .eq(names(&pkg.id)?.iter().copied())
                || semver::Version::parse(&pkg.version).is_err()
            {
                return Err(invalid());
            }
            let manifest = fs::read(dir.join("manifest.json")).map_err(io)?;
            Provider::parse(&manifest).ok_or_else(invalid)?;
            if slot != "punctuate" && common.get_or_insert_with(|| manifest.clone()) != &manifest {
                return Err(invalid());
            }
            if all {
                break;
            }
        }
    }
    if stamp != layout.stamp() {
        return Err(invalid());
    }
    for (index, mode) in ["transcribe", "align", "vad", "punctuate"]
        .into_iter()
        .enumerate()
    {
        match layout.0[index + 1].as_deref() {
            Some(path) => probe(runtime, mode, path)?,
            None if mode == "punctuate" => {}
            None => return Err(invalid()),
        }
    }
    if stamp != layout.stamp() {
        return Err(invalid());
    }
    Ok(())
}

// Recheck metadata for each use, not the expensive cryptographic/model probes.
// The bounded cache is process-local; a new CLI invocation verifies independently.
fn verified(layout: &Layout, managed: bool, trusted: &[u8]) -> Option<Descriptor> {
    if layout.0[..4].contains(&None) {
        return None;
    }
    static CHECKED: Mutex<VecDeque<(String, Descriptor)>> = Mutex::new(VecDeque::new());
    let stamp = layout.stamp();
    let key = format!("{managed}:{stamp}:{}", hex(Sha256::digest(trusted)));
    if let Some((_, d)) = CHECKED.lock().ok()?.iter().find(|(k, _)| k == &key) {
        return Some(d.clone());
    }
    verify(layout, trusted, &stamp).ok()?;
    let d = layout.descriptor(managed)?;
    if layout.stamp() != stamp {
        return None;
    }
    let mut cache = CHECKED.lock().ok()?;
    if cache.len() >= 16 {
        cache.pop_front();
    }
    cache.push_back((key, d.clone()));
    Some(d)
}

fn independent(dir: &Path, default: &Layout) -> Vec<Layout> {
    let root = dir.join("native-profiles");
    let mut paths = BTreeSet::new();
    if let Some(bundle) = current(dir, "speech") {
        paths.insert(bundle);
    }
    if fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir())
        && let Ok(entries) = fs::read_dir(root)
    {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(s) = name.to_str() else { continue };
            if (1..=64).contains(&s.len())
                && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && entry.file_type().is_ok_and(|m| m.is_dir())
            {
                paths.insert(entry.path());
            }
        }
    }
    paths
        .into_iter()
        .filter_map(|path| {
            let alt = default.standalone(path);
            (&alt != default).then_some(alt)
        })
        .collect()
}

fn preference(dir: &Path) -> Option<String> {
    let path = dir.join(CHOICE);
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= 64 => Some(fs::read_to_string(path).unwrap_or_default()),
        Ok(_) => Some(String::new()),
        Err(_) => None,
    }
}

fn resolve(dir: &Path, trusted: &[u8]) -> Option<Route> {
    let default = Layout::managed(dir);
    if let Some(id) = preference(dir) {
        // If a normal update installed the pinned payload as the default, use
        // the same deduplication order as discovery, not a hidden second copy.
        if default.descriptor(true).is_some_and(|d| d.id == id)
            && verified(&default, true, trusted).is_some_and(|d| d.id == id)
        {
            return default.route();
        }
        for layout in independent(dir, &default) {
            if layout.descriptor(false).is_some_and(|d| d.id == id)
                && verified(&layout, false, trusted).is_some_and(|d| d.id == id)
            {
                return layout.route();
            }
        }
    }
    default.route()
}

fn engine(dir: &Path, trusted: &[u8], config: Option<&Path>) -> Result<Option<Profiles>> {
    if preference(dir).as_deref() == Some("python") {
        match Profiles::checked_python(config) {
            Ok(profiles) => return Ok(Some(profiles)),
            Err(error) => {
                // Never silently run an unrecognized default program under a
                // manual Python pin. A still-installed native default is safe.
                return Layout::managed(dir)
                    .route()
                    .map(Profiles::from_native)
                    .map(Some)
                    .ok_or(error);
            }
        }
    }
    Ok(resolve(dir, trusted).map(Profiles::from_native))
}

// Explicit CLI benchmark: use the selected signed native set, independently
// of a Python preference. Never run speech.json or change the default backend.
pub(crate) fn benchmark() -> Result<Route> {
    let missing = || {
        Error::new(
            "PERF_BACKEND",
            "未找到已验证的原生 ONNX 全套组件。请在「模型与组件」检查安装。",
        )
    };
    let dir = root().map_err(|_| missing())?;
    let route = resolve(&dir, TRUSTED).ok_or_else(missing)?;
    let layout = Layout([
        Some(route.runtime.clone()),
        route.sensevoice.clone(),
        route.align.clone(),
        route.vad.clone(),
        route.punctuate.clone(),
    ]);
    let descriptor =
        verified(&layout, layout == Layout::managed(&dir), TRUSTED).ok_or_else(missing)?;
    if descriptor.name != Provider::OnnxCpu.name()
        || layout.route().ok_or_else(missing)?.identity != route.identity
    {
        return Err(missing());
    }
    Ok(route)
}

pub(crate) fn effective() -> Result<Option<Profiles>> {
    let Ok(dir) = root() else { return Ok(None) };
    engine(&dir, TRUSTED, Profiles::default_path().as_deref())
}

fn unavailable() -> Error {
    Error::new(
        "PROFILE_UNAVAILABLE",
        "该后端当前不可用，请重新检查本机组件。",
    )
}

pub(super) fn action(dir: &Path, op: &str, id: &str, input: Option<&str>) -> Result<Value> {
    if input.is_some()
        || (op == "profiles" && !id.is_empty())
        || (op == "select"
            && id != "auto"
            && id != "python"
            && (id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit())))
    {
        return Err(Error::new(
            "PROFILE_ARGUMENT",
            "只接受本机原生标识、python 或 auto。",
        ));
    }
    if std::env::var_os("PODCAST_SPEECH_CONFIG").is_some() {
        return if op == "profiles" {
            Ok(json!({"profiles":[],"override":true}))
        } else {
            Err(Error::new(
                "PROFILE_OVERRIDE",
                "指定的语音配置优先，不能切换推理后端。",
            ))
        };
    }
    registry(dir, (op == "select").then_some(id), TRUSTED)
}

fn registry(dir: &Path, change: Option<&str>, trusted: &[u8]) -> Result<Value> {
    registry_at(dir, change, trusted, Profiles::default_path().as_deref())
}

fn registry_at(
    dir: &Path,
    change: Option<&str>,
    trusted: &[u8],
    config: Option<&Path>,
) -> Result<Value> {
    let busy = || {
        Error::new(
            "PROFILE_BUSY",
            "组件安装或语音、媒体任务占用中，请稍后再切换。",
        )
    };
    if !dir.is_dir() && change.is_some() {
        return Err(unavailable());
    }
    let _locks = if change.is_some() {
        if dir.canonicalize().map_err(io)? != dir
            || fs::symlink_metadata(dir.join("lock")).is_ok_and(|m| !m.is_file())
        {
            return Err(unavailable());
        }
        let op = operation_lock(dir).map_err(|_| busy())?;
        let usage = File::open(dir).map_err(io)?;
        usage.try_lock().map_err(|_| busy())?;
        Some((op, usage))
    } else {
        None
    };
    let python = Profiles::checked_python(config);
    let available = python.is_ok();
    let detected = config.is_some_and(Path::exists);
    let reason = python.as_ref().err().map(|e| e.message.as_str());
    if change == Some("python")
        && let Err(error) = &python
    {
        return Err(error.clone());
    }
    let default = Layout::managed(dir);
    let alternatives = independent(dir, &default);
    let mut profiles = Vec::new();
    let mut saved = preference(dir);
    // A lone default is not a choice: avoid launching model probes solely for
    // a read-only label on the overwhelmingly common single-install path.
    if !alternatives.is_empty() {
        for (i, layout) in std::iter::once(&default).chain(&alternatives).enumerate() {
            if let Some(d) = verified(layout, i == 0, trusted)
                && !profiles.iter().any(|p: &Descriptor| p.id == d.id)
            {
                profiles.push(d);
            }
        }
    }
    if let Some(id) = change {
        let path = dir.join(CHOICE);
        let managed = if id == "auto" {
            true
        } else if id == "python" {
            false
        } else {
            if profiles.len() < 2 && !available {
                return Err(unavailable());
            }
            profiles
                .iter()
                .find(|d| d.id == id)
                .ok_or_else(unavailable)?
                .managed
        };
        if managed {
            if saved.is_some() {
                fs::remove_file(path).map_err(io)?;
            }
            saved = None;
        } else {
            atomic(&path, id.as_bytes())?;
            saved = Some(id.into());
        }
    }
    let selected = saved
        .as_ref()
        .and_then(|id| profiles.iter().find(|p| !p.managed && &p.id == id));
    let current = selected.or_else(|| profiles.iter().find(|p| p.managed));
    let automatic = default.0[0].is_some().then(|| {
        if default.0[..4].contains(&None) {
            "自动 · 当前原生配置".into()
        } else {
            default
                .descriptor(true)
                .map(|d| format!("{} · {} · {}", d.name, d.version, &d.id[..8]))
                .unwrap_or_else(|| "自动 · 当前原生配置".into())
        }
    });
    let pinned = saved.as_deref() == Some("python");
    let python_active = available && (pinned || (selected.is_none() && automatic.is_none()));
    let active_id = if python_active {
        Some("python")
    } else {
        current.map(|p| p.id.as_str())
    };
    Ok(json!({
        "profiles":profiles,"current":active_id,"automatic":automatic,
        "nativeReady":!default.0[..3].contains(&None),
        "python":{"available":available,"reason":reason,"detected":detected,"pinned":pinned},
        "fallback":saved.is_some()&&selected.is_none()&&!(pinned&&available)
    }))
}
#[cfg(all(test, unix))]
mod tests;
