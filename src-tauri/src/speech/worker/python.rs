//! Inspect only the existing configure-speech.py layout. Never execute the
//! configured program to discover a backend. Actual jobs use Worker::start.
use super::{Error, Profile, Profiles, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn unavailable(reason: &str) -> Error {
    Error::new("PROFILE_UNAVAILABLE", reason)
}

fn short(hash: Sha256) -> String {
    hash.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn python(program: &Path) -> bool {
    let Some(name) = program.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(name, "python" | "python3")
        || name
            .strip_prefix("python3.")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

// The stamp changes on replacement even if the saved model label is stale.
// Only metadata of potentially large weights is observed.
fn stamp(hash: &mut Sha256, path: &Path, reason: &str) -> Result<()> {
    let meta = fs::metadata(path).map_err(|_| unavailable(reason))?;
    if !path.is_absolute() || !meta.is_file() {
        return Err(unavailable(reason));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o444 == 0 {
            return Err(unavailable(reason));
        }
    }
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update(meta.len().to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        for n in [
            meta.dev(),
            meta.ino(),
            meta.mtime() as u64,
            meta.mtime_nsec() as u64,
            meta.ctime() as u64,
            meta.ctime_nsec() as u64,
        ] {
            hash.update(n.to_le_bytes());
        }
    }
    #[cfg(not(unix))]
    hash.update(format!("{:?}", meta.modified()));
    Ok(())
}

fn script(hash: &mut Sha256, path: &Path, expected: &[u8]) -> Result<()> {
    let reason = "Python 工作脚本缺失或与本版本不兼容。";
    stamp(hash, path, reason)?;
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == expected.len() as u64)
        || fs::read(path).map_err(|_| unavailable(reason))? != expected
    {
        return Err(unavailable(reason));
    }
    hash.update(expected);
    Ok(())
}

fn weights(hash: &mut Sha256, dir: &str, files: &[&str], stage: &str) -> Result<()> {
    for file in files {
        let path = Path::new(dir).join(file);
        let reason = format!("Python {stage}模型缺失或不可读。");
        stamp(hash, &path, &reason)?;
        if !fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
            return Err(unavailable(&reason));
        }
    }
    Ok(())
}

fn check_stage(profile: &Profile, stage: &str, hash: &mut Sha256) -> Result<()> {
    let reason = "未找到可用的 Python 虚拟环境。";
    let bin = &profile.program;
    if !python(bin) || !bin.is_absolute() {
        return Err(unavailable(reason));
    }
    stamp(hash, bin, reason)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !fs::metadata(bin).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
            return Err(unavailable(reason));
        }
    }
    // Deliberately *do not* canonicalize bin: a venv symlink must be launched
    // by its original path for Python to locate that environment.
    let venv = bin
        .parent()
        .filter(|p| p.ends_with("bin"))
        .and_then(Path::parent)
        .ok_or_else(|| unavailable(reason))?;
    stamp(hash, &venv.join("pyvenv.cfg"), reason)?;
    let mut sites = fs::read_dir(venv.join("lib"))
        .map_err(|_| unavailable(reason))?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("python3."))
        .map(|e| e.path().join("site-packages"))
        .filter(|p| p.is_dir());
    let site = sites.next().ok_or_else(|| unavailable(reason))?;
    if sites.next().is_some() {
        return Err(unavailable(reason));
    }
    let unsupported = || unavailable("当前配置不是受支持的 Python 语音配置。");
    let args: Vec<_> = profile.args.iter().map(String::as_str).collect();
    let ["-u", worker, params @ ..] = args.as_slice() else {
        return Err(unsupported());
    };
    let path = Path::new(worker);
    let speech = include_bytes!("../../../../scripts/speech-worker.py");
    let deps: &[&str] = match (stage, params) {
        ("transcribe", ["transcribe", dir, "--provider", "sensevoice"]) => {
            script(hash, path, speech)?;
            script(
                hash,
                &path.with_file_name("sensevoice_provider.py"),
                include_bytes!("../../../../scripts/sensevoice_provider.py"),
            )?;
            weights(hash, dir, &["model.int8.onnx", "tokens.txt"], "转写")?;
            &["sherpa_onnx", "numpy"]
        }
        ("transcribe", ["transcribe", dir, "--provider", "faster-whisper"]) => {
            script(hash, path, speech)?;
            weights(
                hash,
                dir,
                &["model.bin", "config.json", "tokenizer.json"],
                "转写",
            )?;
            &["faster_whisper", "ctranslate2", "numpy"]
        }
        ("align", ["align", dir]) => {
            script(hash, path, speech)?;
            weights(hash, dir, &["model.pt", "config.yaml"], "对齐")?;
            &["funasr", "torch"]
        }
        ("vad", []) => {
            script(
                hash,
                path,
                include_bytes!("../../../../scripts/vad-worker.py"),
            )?;
            let vad = site.join("faster_whisper/assets/silero_vad_v6.onnx");
            stamp(hash, &vad, "Python 语音检测模型缺失。")?;
            if !fs::metadata(&vad).is_ok_and(|m| m.len() > 0) {
                return Err(unavailable("Python 语音检测模型为空。"));
            }
            &["faster_whisper", "onnxruntime", "numpy"]
        }
        ("punctuate", [dir]) => {
            script(
                hash,
                path,
                include_bytes!("../../../../scripts/punctuation-worker.py"),
            )?;
            weights(hash, dir, &["model.int8.onnx"], "标点")?;
            &["sherpa_onnx"]
        }
        _ => return Err(unsupported()),
    };
    for dep in deps {
        stamp(
            hash,
            &site.join(dep).join("__init__.py"),
            &format!("Python 缺少运行依赖 {dep}。"),
        )?;
    }
    Ok(())
}

impl Profiles {
    pub(crate) fn default_path() -> Option<PathBuf> {
        std::env::var_os("XDG_CONFIG_HOME")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|base| base.join("podcast-desktop/speech.json"))
    }

    // This stricter recognizer gates only the new manual Python option. It
    // must not break pre-existing custom runners or explicit config overrides.
    pub(crate) fn checked_python(path: Option<&Path>) -> Result<Self> {
        let path = path.ok_or_else(|| unavailable("未配置 Python 语音环境。"))?;
        if !fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 131072) {
            return Err(unavailable("未找到可用的 Python 语音配置。"));
        }
        let data = fs::read(path).map_err(|_| unavailable("Python 语音配置不可读。"))?;
        Self::from_config(&data, true)
    }

    pub(super) fn from_config(data: &[u8], checked: bool) -> Result<Self> {
        let mut profiles: Self = serde_json::from_slice(data).map_err(|e| {
            if checked {
                unavailable("Python 语音配置格式无效。")
            } else {
                Error::new("SPEECH_CONFIG", e.to_string())
            }
        })?;
        let mut config = Sha256::new();
        config.update(data);
        let mut stages = vec![
            ("transcribe", &mut profiles.transcribe),
            ("align", &mut profiles.align),
        ];
        if let Some(p) = &mut profiles.vad {
            stages.push(("vad", p));
        }
        if let Some(p) = &mut profiles.punctuate {
            stages.push(("punctuate", p));
        }
        if checked {
            for (stage, profile) in &stages {
                check_stage(profile, stage, &mut config)?;
            }
        }
        let set = short(config);
        for (_, profile) in stages {
            if python(&profile.program) {
                let mut worker = Sha256::new();
                worker.update(profile.program.as_os_str().as_encoded_bytes());
                for arg in &profile.args {
                    worker.update([0]);
                    worker.update(arg.as_bytes());
                }
                profile.identity =
                    Some(format!("Python · 配置 {set} · worker {}", short(worker)).into());
            }
        }
        Ok(profiles)
    }
}
