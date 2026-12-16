//! Signed, per-user macOS component store shared by the desktop and podcastctl.
#[cfg(all(test, target_os = "macos"))]
mod acceptance;
mod batch;
mod models;
#[cfg(hatecut_release_check)]
mod release_check;
#[cfg(hatecut_release_check)]
pub(crate) use release_check::release_check_vad;
pub(crate) mod profiles;
use crate::github;
use crate::live::{Error, Result};
#[cfg(test)]
use batch::ordered_downloads;
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

const IDS: [&str; 3] = ["speech", "punctuate", "media"];
pub(crate) fn names(id: &str) -> Result<&'static [&'static str]> {
    match id {
        "speech" => Ok(&[
            "podcast-speech",
            "libonnxruntime.dylib",
            "libsherpa-onnx-c-api.dylib",
            "model.int8.onnx",
            "tokens.txt",
            "align.onnx",
            "vad.onnx",
        ]),
        "runtime" => Ok(&[
            "podcast-speech",
            "libonnxruntime.dylib",
            "libsherpa-onnx-c-api.dylib",
        ]),
        "sensevoice" => Ok(&["model.int8.onnx", "tokens.txt"]),
        "align" => Ok(&["align.onnx"]),
        "vad" => Ok(&["vad.onnx"]),
        "punctuate" => Ok(&["punc.onnx"]),
        "media" => Ok(&["ffmpeg", "ffprobe", "COPYING.LGPLv2.1", "LICENSE.md"]),
        _ => Err(Error::new("COMPONENT_ID", "未知组件。")),
    }
}
#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    name: String,
    size: u64,
    packed: u64,
    sha256: String,
}
#[derive(Clone, Deserialize, Serialize)]
struct Package {
    id: String,
    version: String,
    arch: String,
    files: Vec<Entry>,
}
fn io(e: impl ToString) -> Error {
    Error::new("COMPONENT_IO", e.to_string())
}
fn invalid() -> Error {
    Error::new(
        "COMPONENT_INVALID",
        "组件签名、平台或文件校验失败。请重新获取匹配的组件。",
    )
}
fn source_error() -> Error {
    Error::new(
        "COMPONENT_SOURCE",
        "无法读取组件源。请检查目录或下载地址并重试。",
    )
}
fn root() -> Result<PathBuf> {
    #[cfg(hatecut_release_check)]
    return Ok(crate::release_check::scratch()?.join("component-store"));
    #[cfg(hatecut_manual_preview)]
    return Ok(crate::manual_preview::root()?.join("components"));
    #[cfg(not(any(hatecut_release_check, hatecut_manual_preview)))]
    Ok(std::env::home_dir()
        .ok_or_else(source_error)?
        .join("Library/Application Support/com.podcasteditor.desktop/components"))
}
fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    file.as_file().sync_all().map_err(io)?;
    file.persist(path).map_err(io)?;
    Ok(())
}
fn pointer(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.active"))
}
pub(crate) fn current(dir: &Path, id: &str) -> Option<PathBuf> {
    let leaf = fs::read_to_string(pointer(dir, id)).ok()?;
    (leaf.starts_with(&format!("{id}-"))
        && leaf.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .then(|| dir.join(leaf))
}
pub(crate) fn active(id: &str) -> Option<PathBuf> {
    if cfg!(hatecut_manual_preview) {
        return None;
    }
    if id == "speech" {
        return models::GROUP
            .iter()
            .all(|part| active(part).is_some())
            .then(|| active("runtime"))
            .flatten();
    }
    let path = models::folder(&root().ok()?, id)?;
    names(id)
        .ok()?
        .iter()
        .all(|n| path.join(n).is_file())
        .then_some(path)
}
fn size(p: &Path) -> u64 {
    p.metadata().map(|m| m.len()).unwrap_or(0)
}
fn source(input: Option<&str>) -> String {
    if cfg!(hatecut_manual_preview) {
        return String::new();
    }
    input
        .map(String::from)
        .or_else(|| std::env::var("PODCAST_COMPONENT_SOURCE").ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| github::BASE.to_owned())
}

fn list(dir: &Path) -> Value {
    let rows = models::ROWS.map(|id| models::row(dir, id));
    let mut speech = models::row(dir, "speech");
    speech["bytes"] = json!(
        rows[..4]
            .iter()
            .map(|r| r["bytes"].as_u64().unwrap_or(0))
            .sum::<u64>()
    );
    speech["version"] = rows[0]["version"].clone();
    json!({"items":[speech,rows[4],rows[5]],"models":rows,"hasSpeechPreference":dir.join(profiles::CHOICE).is_file(),"source":source(None),"override":std::env::var_os("PODCAST_SPEECH_CONFIG").is_some()})
}
fn check_pause(dir: &Path, id: &str, batch: bool) -> Result<()> {
    if dir.join(format!("{id}.pause")).exists() || (batch && dir.join("setup.pause").exists()) {
        return Err(Error::new(
            "COMPONENT_PAUSED",
            "已暂停，再次安装可继续下载。",
        ));
    }
    Ok(())
}
#[derive(Clone, Copy)]
struct Upstream {
    folder: &'static str,
    archive: &'static str,
    hash: &'static str,
    bytes: u64,
}
fn upstream(source: &Path, id: &str, entry: &Entry) -> Option<Upstream> {
    if !source.to_str().is_some_and(github::component_source)
        && (!source.is_absolute() || !source.join("upstream.txt").is_file())
    {
        return None;
    }
    match (id, entry.name.as_str(), entry.sha256.as_str()) {
        (
            "speech",
            "model.int8.onnx",
            "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51",
        ) => Some(Upstream {
            folder: "asr-models",
            archive: "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17",
            hash: "7d1efa2138a65b0b488df37f8b89e3d91a60676e416f515b952358d83dfd347e",
            bytes: 163002883,
        }),
        (
            "punctuate",
            "punc.onnx",
            "65a3fb9f5ad7bfb96bf69e0dc4481df97f6ee60513c1d94ce981ba6effd524b1",
        ) => Some(Upstream {
            folder: "punctuation-models",
            archive: "sherpa-onnx-punct-ct-transformer-zh-en-vocab272727-2024-04-12-int8",
            hash: "c0d5aa5f8eeb686032345e180bedf39319dc2e0556781c6264bcadba8328a6e1",
            bytes: 64717756,
        }),
        _ => None,
    }
}
fn part_path(dir: &Path, id: &str, e: &Entry, remote: Option<Upstream>) -> PathBuf {
    let digest = remote.map_or(e.sha256.as_str(), |u| u.hash);
    dir.join(format!("{id}-{digest}.part"))
}
fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    let mut reader = File::open(path).map_err(io)?;
    let mut buf = [0u8; 65536];
    loop {
        let n = reader.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
fn copy_verified_vad(part: &Path, target: &Path, entry: &Entry) -> Result<()> {
    if size(part) != entry.size || digest(part)? != entry.sha256 {
        let _ = fs::remove_file(part);
        return Err(invalid());
    }
    fs::copy(part, target).map_err(io)?;
    Ok(())
}
impl Upstream {
    fn extract(self, part: &Path, target: &Path, e: &Entry) -> Result<()> {
        if size(part) != self.bytes || digest(part)? != self.hash {
            let _ = fs::remove_file(part);
            return Err(Error::new(
                "COMPONENT_INVALID",
                "上游归档校验失败，已移除损坏的下载。请重试或选择完整离线包。",
            ));
        }
        self.member(part, target, e, "model.int8.onnx")
    }
    fn member(self, part: &Path, target: &Path, e: &Entry, member: &str) -> Result<()> {
        // The archive is pinned. Only stream the expected member into our own file.
        let ok = Command::new("/usr/bin/tar")
            .arg("-xOf")
            .arg(part)
            .arg(format!("{}/{member}", self.archive))
            .stdout(File::create(target).map_err(io)?)
            .status()
            .map_err(io)?
            .success();
        if !ok || size(target) != e.size || digest(target)? != e.sha256 {
            return Err(invalid());
        }
        Ok(())
    }
}

struct Transfer<'a> {
    dir: &'a Path,
    id: &'a str,
    source: &'a str,
    done: u64,
    total: u64,
    batch: bool,
}
impl Transfer<'_> {
    fn progress(&self, n: u64) -> Result<()> {
        self.stage(
            n,
            if Path::new(self.source).is_absolute() {
                "local"
            } else {
                "download"
            },
        )
    }
    fn stage(&self, n: u64, phase: &str) -> Result<()> {
        atomic(
            &self.dir.join(format!("{}.progress", self.id)),
            json!({"received":self.done+n,"total":self.total,"phase":phase})
                .to_string()
                .as_bytes(),
        )
    }
    fn fetch(&self, name: &str, dest: &Path, limit: u64, resume: bool) -> Result<()> {
        if resume {
            check_pause(self.dir, self.id, self.batch)?;
        }
        if self.source.is_empty() {
            return Err(Error::new(
                "COMPONENT_UNCONFIGURED",
                "未配置组件下载源，请选择已签名的离线组件目录。",
            ));
        }
        let base = self.source.trim_end_matches('/');
        if fs::symlink_metadata(dest).is_ok_and(|m| !m.is_file()) {
            return Err(invalid());
        }
        if Path::new(base).is_absolute() {
            let path = Path::new(base).join(name);
            if !path.is_file() || size(&path) > limit {
                return Err(source_error());
            }
            fs::copy(path, dest).map_err(io)?;
            return Ok(());
        }
        let loopback = base
            .strip_prefix("http://")
            .and_then(|s| s.split('/').next())
            .and_then(|s| s.split_once(':'))
            .is_some_and(|(h, p)| {
                matches!(h, "127.0.0.1" | "localhost") && p.parse::<u16>().is_ok()
            });
        if !base.starts_with("https://") && !loopback {
            return Err(source_error());
        }
        if resume && size(dest) == limit {
            return Ok(());
        }
        let mut cmd = Command::new("/usr/bin/curl");
        cmd.args([
            "-q",
            "--globoff",
            "--fail",
            "--silent",
            "--connect-timeout",
            "10",
            "--speed-time",
            "30",
            "--speed-limit",
            "100",
            "--retry",
            "2",
            "--max-filesize",
            &limit.to_string(),
        ]);
        let (url, auth) = if github::component_source(base) {
            if self.id == "media" {
                return Err(Error::new(
                    "COMPONENT_SOURCE",
                    "此版本仅提供内置基础音频工具。",
                ));
            }
            let tag = if name == "speech-align.onnx.gz" {
                "v0.1.8-beta.1"
            } else {
                github::BASE.rsplit('/').next().unwrap()
            };
            github::resolve(github::COMPONENT_REPO, tag, name)?
        } else {
            (format!("{base}/{name}"), None)
        };
        if auth.is_some() {
            cmd.args([
                "--header",
                "@-",
                "--header",
                "Accept: application/octet-stream",
            ])
            .stdin(Stdio::piped());
        }
        if github::component_source(base)
            || base.starts_with("https://github.com/k2-fsa/sherpa-onnx/releases/download/")
        {
            cmd.args(["--location", "--max-redirs", "5", "--proto-redir", "=https"]);
        }
        if !resume {
            cmd.args(["--max-time", "8", "--retry", "0"]);
        }
        if resume {
            cmd.args(["-C", "-"]);
        }
        let mut child = cmd.arg("-o").arg(dest).arg(url).spawn().map_err(io)?;
        if let Some(header) = auth
            && let Err(e) = child.stdin.take().unwrap().write_all(header.as_bytes())
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io(e));
        }
        loop {
            if let Some(status) = child.try_wait().map_err(io)? {
                if status.success() && size(dest) <= limit {
                    return Ok(());
                }
                if status.code() == Some(33) {
                    let _ = fs::remove_file(dest);
                }
                let message = match status.code() {
                    Some(6) => "无法解析下载域名，请检查网络或使用完整离线包。",
                    Some(22) => "服务器拒绝访问或文件不存在，请检查组件来源。",
                    Some(28) => "下载超时，再次安装可续传。",
                    Some(33) => "服务器不支持续传，已清除残片，请重新安装。",
                    Some(35 | 60) => "无法建立可信 HTTPS 连接，请检查网络或使用完整离线包。",
                    _ => "无法下载组件，请检查网络或选择已解压的完整离线包。",
                };
                return Err(Error::new("COMPONENT_SOURCE", message));
            }
            if resume
                && let Err(e) = check_pause(self.dir, self.id, self.batch)
                    .and_then(|_| self.progress(size(dest)))
            {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    fn fetch_payload(&self, group: &str, entry: &Entry, remote: Option<Upstream>) -> Result<()> {
        let dest = part_path(self.dir, self.id, entry, remote);
        if github::component_source(self.source)
            && (group == "speech" || cfg!(hatecut_release_check) && group == "vad")
            && entry.name == "vad.onnx"
        {
            return Transfer {
                source: models::VAD_BASE,
                ..*self
            }
            .fetch("silero_vad_v6.onnx", &dest, entry.size, true);
        }
        if let Some(upstream) = remote {
            let base = format!(
                "https://github.com/k2-fsa/sherpa-onnx/releases/download/{}",
                upstream.folder
            );
            return Transfer {
                source: &base,
                ..*self
            }
            .fetch(
                &format!("{}.tar.bz2", upstream.archive),
                &dest,
                upstream.bytes,
                true,
            );
        }
        self.fetch(
            &format!("{group}-{}.gz", entry.name),
            &dest,
            entry.packed,
            true,
        )
    }

    fn stage_dir(&self) -> Result<tempfile::TempDir> {
        tempfile::Builder::new()
            .prefix(&format!("{}-", self.id))
            .tempdir_in(self.dir)
            .map_err(io)
    }

    fn prepare_manifest(&self) -> Result<(tempfile::TempDir, Package)> {
        self.prepare_manifest_for(models::package(self.id))
    }

    fn prepare_manifest_for(&self, group: &str) -> Result<(tempfile::TempDir, Package)> {
        let stage = self.stage_dir()?;
        let path = stage.path();
        let manifest = path.join("manifest.json");
        let sig = path.join("signature");
        let key = path.join("public.pem");
        self.fetch(&format!("{group}.json"), &manifest, 65536, false)?;
        self.fetch(&format!("{group}.json.sig"), &sig, 4096, false)?;
        let trusted: &[u8] = include_bytes!("components-public.pem");
        // The independent release-check signer is compile-time-only and only
        // validates its standalone catalogue. Never change normal app trust.
        #[cfg(hatecut_release_check)]
        let trusted = if group == "vad" && github::component_source(self.source) {
            include_bytes!(env!("HATECUT_CLIENT_COMPONENT_KEY"))
        } else {
            trusted
        };
        // Only isolated unit tests can supply an in-memory signer's public half.
        #[cfg(all(test, target_os = "macos"))]
        let trusted = acceptance::fixture_or(trusted);
        fs::write(&key, trusted).map_err(io)?;
        let status = Command::new("/usr/bin/openssl")
            .args(["dgst", "-sha256", "-verify"])
            .arg(key)
            .arg("-signature")
            .arg(sig)
            .arg(&manifest)
            .stdout(Stdio::null())
            .status()
            .map_err(io)?;
        if !status.success() {
            return Err(invalid());
        }
        let data = fs::read(&manifest).map_err(io)?;
        let package: Package = serde_json::from_slice(&data).map_err(|_| invalid())?;
        if package.id != group
            || package.arch != std::env::consts::ARCH
            || package.version.is_empty()
            || !package
                .files
                .iter()
                .map(|f| f.name.as_str())
                .eq(names(group)?.iter().copied())
            || package.files.iter().any(|e| {
                e.size == 0
                    || e.size > 4_000_000_000
                    || e.packed == 0
                    || e.packed > 4_000_000_000
                    || e.sha256.len() != 64
                    || !e.sha256.bytes().all(|c| c.is_ascii_hexdigit())
            })
        {
            return Err(invalid());
        }
        Ok((stage, package))
    }

    fn check_version(&self, package: &Package) -> Result<()> {
        let version = semver::Version::parse(&package.version).map_err(|_| invalid())?;
        if let Some(local) = models::folder(self.dir, self.id)
            .and_then(|d| fs::read(d.join("manifest.json")).ok())
            .and_then(|data| serde_json::from_slice::<Package>(&data).ok())
            .and_then(|p| semver::Version::parse(&p.version).ok())
            && version < local
        {
            return Err(Error::new(
                "COMPONENT_DOWNGRADE",
                "组件源版本低于本机，已保留当前安装。",
            ));
        }
        Ok(())
    }

    fn prepare(&self) -> Result<(tempfile::TempDir, Package)> {
        let prepared = self.prepare_manifest()?;
        self.check_version(&prepared.1)?;
        Ok(prepared)
    }

    fn install(
        &mut self,
        inspect: bool,
        repair: bool,
        prepared: Option<(tempfile::TempDir, Package)>,
    ) -> Result<Option<Value>> {
        let downloaded = prepared.is_some();
        let (stage, package) = match prepared {
            Some(prepared) => prepared,
            None => self.prepare()?,
        };
        let dir = self.dir;
        let id = self.id;
        let group = models::package(id);
        let path = stage.path();
        if inspect && id != "speech" {
            return Ok(Some(models::plans(&package, self.source)[id].clone()));
        }
        let selected = names(id)?;
        let source = Path::new(self.source);
        let files: Vec<_> = package
            .files
            .iter()
            .filter(|e| selected.contains(&e.name.as_str()))
            .map(|e| (e, upstream(source, group, e)))
            .collect();
        let online = github::component_source(self.source) && group == "speech";
        let asr = files
            .iter()
            .find(|(e, _)| e.name == "model.int8.onnx")
            .and_then(|(e, u)| u.map(|u| (e, u)));
        let tokens = online && asr.is_some();
        self.total = files
            .iter()
            .map(|(e, u)| match e.name.as_str() {
                "tokens.txt" if tokens => 0,
                "vad.onnx" if online => e.size,
                _ => u.map_or(e.packed, |u| u.bytes),
            })
            .sum();
        let bytes = files.iter().map(|(e, _)| e.size).sum::<u64>();
        let needed = bytes + self.total;
        if inspect {
            return Ok(Some(
                json!({"version":package.version,"download":self.total,"bytes":bytes,"required":needed,"models":models::plans(&package,self.source)}),
            ));
        }

        if repair && let Some(local) = active(id) {
            self.stage(0, "verify")?;
            let mut valid = true;
            for (entry, _) in &files {
                check_pause(dir, id, self.batch)?;
                let file = local.join(&entry.name);
                if size(&file) != entry.size || digest(&file)? != entry.sha256 {
                    valid = false;
                    break;
                }
            }
            if valid {
                return Ok(None);
            }
        }
        check_space(dir, if downloaded { bytes } else { needed })?;
        for &(e, remote) in &files {
            let part = part_path(dir, id, e, remote);
            if e.name == "tokens.txt" && tokens {
                let (model, archive) = asr.unwrap();
                archive.member(
                    &part_path(dir, id, model, Some(archive)),
                    &path.join(&e.name),
                    e,
                    "tokens.txt",
                )?;
                continue;
            }
            if online && e.name == "vad.onnx" {
                if !downloaded {
                    self.fetch_payload(group, e, remote)?;
                }
                self.stage(e.size, "verify")?;
                copy_verified_vad(&part, &path.join(&e.name), e)?;
                self.done += e.size;
                self.progress(0)?;
                continue;
            }
            if let Some(u) = remote {
                if !downloaded {
                    self.fetch_payload(group, e, remote)?;
                }
                check_pause(dir, id, self.batch)?;
                self.stage(u.bytes, "verify")?;
                u.extract(&part, &path.join(&e.name), e)?;
                self.done += u.bytes;
                self.progress(0)?;
                continue;
            }
            if !downloaded {
                self.progress(0)?;
                self.fetch_payload(group, e, remote)?;
            }
            self.stage(e.packed, "verify")?;
            let target = path.join(&e.name);
            let mut input = GzDecoder::new(File::open(&part).map_err(io)?).take(e.size + 1);
            let mut out = File::create(&target).map_err(io)?;
            let mut hash = Sha256::new();
            let mut buf = [0u8; 65536];
            let mut written = 0;
            loop {
                check_pause(dir, id, self.batch)?;
                let n = match input.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(_) => {
                        let _ = fs::remove_file(&part);
                        return Err(invalid());
                    }
                };
                hash.update(&buf[..n]);
                out.write_all(&buf[..n]).map_err(io)?;
                written += n as u64;
            }
            if written != e.size
                || size(&part) != e.packed
                || hash
                    .finalize()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
                    != e.sha256
            {
                let _ = fs::remove_file(&part);
                return Err(invalid());
            }
            #[cfg(unix)]
            if matches!(e.name.as_str(), "podcast-speech" | "ffmpeg" | "ffprobe") {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).map_err(io)?;
            }
            self.done += e.packed;
            self.progress(0)?;
        }
        self.stage(0, "load")?;
        // Load each model before switching the active pointer.
        let speech = if matches!(id, "speech" | "runtime" | "media") {
            path.to_owned()
        } else {
            active("runtime")
                .ok_or_else(|| Error::new("COMPONENT_DEPENDENCY", "请先安装推理运行库。"))?
        };
        let modes: &[&str] = match id {
            "speech" => &["transcribe", "align", "vad"],
            "sensevoice" => &["transcribe"],
            "align" => &["align"],
            "vad" => &["vad"],
            "runtime" => &[],
            "punctuate" => &["punctuate"],
            _ => &["ffmpeg", "ffprobe"],
        };
        for mode in modes {
            check_pause(dir, id, self.batch)?;
            let mut cmd = if id == "media" {
                let mut c = Command::new(path.join(mode));
                c.arg("-version");
                c
            } else {
                let mut c = Command::new(speech.join("podcast-speech"));
                c.arg(mode).arg(path);
                c
            };
            if !cmd
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .status()
                .map_err(io)?
                .success()
            {
                return Err(Error::new(
                    "COMPONENT_INVALID",
                    format!(
                        "组件加载自检失败（{mode}），请检查系统版本和处理器架构。原版本已保留。"
                    ),
                ));
            }
        }
        if id == "speech"
            && let Some(punc) = active("punctuate")
        {
            let status = Command::new(path.join("podcast-speech"))
                .arg("punctuate")
                .arg(punc)
                .stdin(Stdio::null())
                .status()
                .map_err(io)?;
            if !status.success() {
                return Err(invalid());
            }
        }
        let old = current(dir, id);
        check_pause(dir, id, self.batch)?;
        let leaf = path.file_name().unwrap().to_str().unwrap();
        atomic(&pointer(dir, id), leaf.as_bytes())?;
        let _ = stage.keep();
        if let Some(old) = old {
            let _ = fs::remove_dir_all(old);
        }
        if id == "speech" {
            for part in models::GROUP {
                models::remove(dir, part)?;
            }
        }
        models::retire_legacy_files(dir, id)?;
        for &(e, remote) in &files {
            let _ = fs::remove_file(part_path(dir, id, e, remote));
        }
        Ok(None)
    }
}
fn check_space(dir: &Path, needed: u64) -> Result<()> {
    let df = Command::new("/bin/df")
        .arg("-kP")
        .arg(dir)
        .output()
        .map_err(io)?;
    let free = String::from_utf8_lossy(&df.stdout)
        .lines()
        .nth(1)
        .and_then(|s| s.split_whitespace().nth(3))
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| io("无法检查可用空间。"))?;
    if free.saturating_mul(1024) < needed {
        return Err(Error::new("COMPONENT_SPACE", "磁盘可用空间不足。"));
    }
    Ok(())
}

pub(crate) fn operation_lock(dir: &Path) -> Result<File> {
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("lock"))
        .map_err(io)?;
    lock.try_lock()
        .map_err(|_| Error::new("COMPONENT_BUSY", "已有组件操作正在进行。"))?;
    Ok(lock)
}

pub fn action(op: &str, id: &str, input: Option<&str>) -> Result<Value> {
    #[cfg(hatecut_manual_preview)]
    crate::manual_preview::component_action(op)?;
    let dir = root()?;
    if matches!(op, "profiles" | "select") {
        return profiles::action(&dir, op, id, input);
    }
    if id == "setup" && op == "pause" && cfg!(target_os = "macos") {
        fs::create_dir_all(&dir).map_err(io)?;
        fs::write(dir.join("setup.pause"), []).map_err(io)?;
        return Ok(list(&dir));
    }
    if (op == "repair" && id.is_empty()) || op == "setup" {
        if !matches!(id, "" | "speech") {
            return Err(Error::new(
                "COMPONENT_ID",
                "一键安装仅支持默认组合或 --id speech。",
            ));
        }
        if op == "setup" && !Path::new(&source(input)).is_absolute() {
            if !cfg!(target_os = "macos") {
                return Err(Error::new("COMPONENT_PLATFORM", "组件包仅支持 macOS。"));
            }
            return batch::setup(&dir, id, &source(input));
        }
        for (part, label) in [
            ("runtime", "推理运行库"),
            ("sensevoice", "语音识别"),
            ("align", "逐字对齐"),
            ("vad", "语音检测"),
            ("punctuate", "智能标点"),
        ] {
            if (id == "speech" && part == "punctuate") || (op == "setup" && active(part).is_some())
            {
                continue;
            }
            action(
                if op == "setup" { "install" } else { "repair" },
                part,
                input,
            )
            .map_err(|mut error| {
                error.message = format!("{label}安装未完成。{}", error.message);
                error
            })?;
        }
        return Ok(list(&dir));
    }
    if op == "list" {
        return Ok(list(&dir));
    }
    if op == "catalog" {
        fs::create_dir_all(&dir).map_err(io)?;
        let base = source(input);
        let mut result = list(&dir);
        result["source"] = json!(base);
        if base.is_empty() {
            return Ok(result);
        }
        std::thread::scope(|scope| {
            for (item, id) in result["items"].as_array_mut().unwrap().iter_mut().zip(IDS) {
                let mut transfer = Transfer {
                    dir: &dir,
                    id,
                    source: &base,
                    done: 0,
                    total: 0,
                    batch: false,
                };
                scope.spawn(move || match transfer.install(true, false, None) {
                    Ok(Some(info)) => item["available"] = info,
                    Err(e) => item["error"] = json!(e),
                    _ => {}
                });
            }
        });
        for (index, part) in models::ROWS.iter().enumerate() {
            let parent = match *part {
                "punctuate" => 1,
                "media" => 2,
                _ => 0,
            };
            let info = result["items"][parent].clone();
            result["models"][index]["available"] = if parent == 0 {
                info["available"]["models"][*part].clone()
            } else {
                info["available"].clone()
            };
            result["models"][index]["error"] = info["error"].clone();
        }
        return Ok(result);
    }
    names(id)?;
    if !cfg!(target_os = "macos") {
        return Err(Error::new("COMPONENT_PLATFORM", "组件包仅支持 macOS。"));
    }
    fs::create_dir_all(&dir).map_err(io)?;
    let pause = dir.join(format!("{id}.pause"));
    if op == "pause" {
        fs::write(pause, []).map_err(io)?;
        return Ok(list(&dir));
    }
    let _lock = operation_lock(&dir)?;
    let _ = fs::remove_file(pause);
    match op {
        "install" | "update" | "inspect" | "repair" => {
            if matches!(id, "sensevoice" | "align" | "vad" | "punctuate")
                && op != "inspect"
                && active("runtime").is_none()
            {
                return Err(Error::new("COMPONENT_DEPENDENCY", "请先安装推理运行库。"));
            }
            let source = source(input);
            let result = Transfer {
                dir: &dir,
                id,
                source: &source,
                done: 0,
                total: 0,
                batch: false,
            }
            .install(op == "inspect", op == "repair", None);
            let _ = fs::remove_file(dir.join(format!("{id}.progress")));
            if let Some(info) = result? {
                return Ok(info);
            }
        }
        "remove" => {
            if id == "speech" && current(&dir, "punctuate").is_some() {
                return Err(Error::new("COMPONENT_DEPENDENCY", "请先移除智能标点。"));
            }
            if id == "runtime" && models::ROWS[1..5].iter().any(|part| active(part).is_some()) {
                return Err(Error::new(
                    "COMPONENT_DEPENDENCY",
                    "请先移除使用运行库的模型。",
                ));
            }
            models::remove(&dir, id)?;
            if id == "speech" {
                for part in models::GROUP {
                    models::remove(&dir, part)?;
                }
            }
            models::retire_legacy_files(&dir, id)?;
        }
        _ => return Err(Error::new("UNKNOWN_COMMAND", "未知组件操作。")),
    }
    Ok(list(&dir))
}
#[tauri::command]
pub async fn component_action(op: String, id: String, input: Option<String>) -> Result<Value> {
    tauri::async_runtime::spawn_blocking(move || action(&op, &id, input.as_deref()))
        .await
        .map_err(io)?
}

#[cfg(test)]
mod upstream_tests;

#[cfg(test)]
mod github_tests;

#[cfg(test)]
mod batch_tests;

// Hold a shared lease through the worker/decoder lifetime. Unlike the installer
// lock this does not block downloading or validating replacement components.
pub(crate) fn usage_guard() -> Result<Option<File>> {
    let Ok(dir) = root() else { return Ok(None) };
    if !dir.exists() {
        return Ok(None);
    }
    let file = File::open(dir).map_err(io)?;
    file.try_lock_shared()
        .map_err(|_| Error::new("COMPONENT_BUSY", "正在更改语音方案或组件，请稍后重试。"))?;
    Ok(Some(file))
}

// Trust the shipped public key, not a key supplied by the installed directory.
pub(crate) fn verify_installed(id: &str, path: &Path) -> Result<()> {
    verified_package(id, path, include_bytes!("components-public.pem")).map(drop)
}

fn verified_package(id: &str, path: &Path, trusted: &[u8]) -> Result<Package> {
    let key = path.join("public.pem");
    let manifest = path.join("manifest.json");
    if size(&key) > 4096
        || size(&manifest) > 65536
        || size(&path.join("signature")) > 4096
        || fs::read(&key).map_err(io)? != trusted
        || !Command::new("/usr/bin/openssl")
            .args(["dgst", "-sha256", "-verify"])
            .arg(&key)
            .arg("-signature")
            .arg(path.join("signature"))
            .arg(&manifest)
            .stdout(Stdio::null())
            .status()
            .map_err(io)?
            .success()
    {
        return Err(invalid());
    }
    let package: Package =
        serde_json::from_slice(&fs::read(manifest).map_err(io)?).map_err(|_| invalid())?;
    if package.id != models::package(id) || package.arch != std::env::consts::ARCH {
        return Err(invalid());
    }
    for name in names(id)? {
        let item = package
            .files
            .iter()
            .find(|item| item.name == *name)
            .ok_or_else(invalid)?;
        let file = path.join(name);
        if size(&file) != item.size || digest(&file)? != item.sha256 {
            return Err(invalid());
        }
    }
    Ok(package)
}
