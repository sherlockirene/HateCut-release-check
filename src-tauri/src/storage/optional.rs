// Individual selections must never call the legacy whole-component removal:
// that also consumes resumable downloads or an older shared speech package.
use super::{
    selection::{Row, Stamp, Target, stale},
    *,
};
use crate::components;
use std::fs::File;

pub(super) fn installer_guard(dir: &Path) -> Result<File> {
    check(&dir.join("lock"))?;
    components::operation_lock(dir).map_err(|_| busy())
}

pub(super) fn exclusive_use(dir: &Path) -> Result<File> {
    let usage = File::open(dir).map_err(failed)?;
    usage
        .try_lock()
        .map_err(|_| Error::new("STORAGE_BUSY", "语音或媒体工具正在工作，请结束任务后重试。"))?;
    Ok(usage)
}

const IDS: [&str; 7] = [
    "runtime",
    "sensevoice",
    "align",
    "vad",
    "punctuate",
    "media",
    "speech",
];
pub(super) fn parts(dir: &Path) -> Result<Vec<Stamp>> {
    check(dir)?;
    if !dir.try_exists().map_err(failed)? {
        return Ok(vec![]);
    }
    let mut files = vec![];
    for entry in fs::read_dir(dir).map_err(failed)? {
        let path = entry.map_err(failed)?.path();
        let Some((id, digest)) = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_suffix(".part"))
            .and_then(|s| s.split_once('-'))
        else {
            continue;
        };
        if IDS.contains(&id)
            && digest.len() == 64
            && digest.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(f) = Stamp::ordinary(&path)
        {
            files.push(f);
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

pub(super) fn downloads(home: &Path, apply: bool) -> Result<Value> {
    let dir = home
        .join("Library/Application Support")
        .join(ID)
        .join("components");
    check(&dir)?;
    let _lock = if apply && dir.try_exists().map_err(failed)? {
        Some(installer_guard(&dir)?)
    } else {
        None
    };
    let files = parts(&dir)?;
    let bytes: u64 = files.iter().map(|f| f.len).sum();
    let items = files
        .iter()
        .map(|f| json!({"name":"未完成下载","path":f.path,"bytes":f.len}))
        .collect::<Vec<_>>();
    if apply {
        for f in files {
            f.unlink()?;
        }
    }
    Ok(json!({"items":items,"bytes":bytes,"applied":apply}))
}

fn basic_media() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let tools = exe.with_file_name("PodcastMedia");
    ["ffmpeg", "ffprobe"].iter().all(|tool| {
        let path = tools.join(tool);
        check(&path).is_ok()
            && fs::symlink_metadata(&path).is_ok_and(|m| {
                #[cfg(unix)]
                {
                    m.is_file() && m.len() > 0 && m.mode() & 0o111 != 0
                }
                #[cfg(not(unix))]
                {
                    m.is_file() && m.len() > 0
                }
            })
    })
}

fn installed(dir: &Path, id: &str) -> Option<PathBuf> {
    let pointer = dir.join(format!("{id}.active"));
    check(&pointer).ok()?;
    if !fs::metadata(&pointer).is_ok_and(|m| m.is_file() && m.len() < 160) {
        return None;
    }
    let path = components::current(dir, id)?;
    check(&path).ok()?;
    path.is_dir().then_some(path)
}

fn standalone(dir: &Path, id: &str, path: &Path) -> Result<Vec<Stamp>> {
    if !matches!(id, "vad" | "punctuate" | "media") || installed(dir, id).as_deref() != Some(path) {
        return Err(stale());
    }
    if id == "vad" && installed(dir, "speech").is_some_and(|p| p.join("vad.onnx").exists()) {
        return Err(stale());
    }
    let mut files = vec![Stamp::ordinary(&dir.join(format!("{id}.active")))?];
    for name in
        components::names(id)?
            .iter()
            .copied()
            .chain(["manifest.json", "public.pem", "signature"])
    {
        files.push(Stamp::ordinary(&path.join(name))?);
    }
    if fs::read_dir(path).map_err(failed)?.count() != files.len() - 1 {
        return Err(stale());
    }
    Ok(files)
}

pub(super) fn verify(dir: &Path, id: &str, path: &Stamp, files: &[Stamp]) -> Result<()> {
    if standalone(dir, id, &path.path)? != files {
        return Err(stale());
    }
    if id == "media" {
        if !basic_media() || bundle().is_err() {
            return Err(Error::new(
                "STORAGE_MEDIA",
                "无法确认内置媒体工具可用，已保留完整 FFmpeg。",
            ));
        }
    } else if std::env::var_os("PODCAST_SPEECH_CONFIG").is_some() {
        return Err(stale());
    }
    components::verify_installed(id, &path.path)
}

pub(super) fn rows(dir: &Path) -> Result<Vec<Row>> {
    let mut result = vec![];
    let parts = parts(dir)?;
    let installer_busy = check(&dir.join("lock")).is_err()
        || dir.join("lock").exists()
            && File::open(dir.join("lock")).map_or(true, |f| f.try_lock().is_err());
    let in_use = exclusive_use(dir).is_err();
    if !parts.is_empty() {
        let bytes = parts.iter().map(|f| f.len).sum();
        let note = if installer_busy {
            "正在安装或下载，请等待任务结束。"
        } else {
            "丢弃断点，下次需从头下载。已安装的组件不受影响。"
        };
        let row = Row::info(
            "downloads",
            "未完成下载",
            note,
            parts.iter().map(|p| p.path.clone()).collect(),
            bytes,
        );
        result.push(if installer_busy {
            row
        } else {
            row.offer(Target::Downloads(parts))
        });
    }
    for (id, label, description) in [
        ("runtime", "语音推理运行库", "本地语音模型共用的运行环境。"),
        (
            "sensevoice",
            "语音转写 · SenseVoiceSmall",
            "生成逐字稿和情绪标记。",
        ),
        ("align", "逐字对齐 · fa-zh", "让文字与音频时间一一对应。"),
        (
            "punctuate",
            "智能标点 · CT-Transformer",
            "移除后不再自动补标点，已生成的文字保留。",
        ),
        (
            "vad",
            "语音检测 · Silero VAD",
            "改用音量判断停顿，分段可能不准，可能提示补装。",
        ),
        (
            "media",
            "完整 FFmpeg",
            "保留内置工具，部分扩展格式可能无法导入或播放。",
        ),
    ] {
        let Some(path) = installed(dir, id).or_else(|| {
            matches!(id, "runtime" | "sensevoice" | "align" | "vad")
                .then(|| installed(dir, "speech"))
                .flatten()
        }) else {
            continue;
        };
        let Ok(parts) = components::names(id)?
            .iter()
            .map(|n| Stamp::ordinary(&path.join(n)))
            .collect::<Result<Vec<_>>>()
        else {
            continue;
        };
        let bytes = parts.iter().map(|f| f.len).sum();
        let mut row = Row::info(
            id,
            label,
            description,
            parts.iter().map(|s| s.path.clone()).collect(),
            bytes,
        );
        if matches!(id, "vad" | "punctuate" | "media") {
            let reason = if installer_busy || in_use {
                Some("语音、媒体或安装任务进行中，稍后重试。")
            } else if id == "media" && !basic_media() {
                Some("未确认内置 FFmpeg 可用，保留当前解码工具。")
            } else if id != "media" && std::env::var_os("PODCAST_SPEECH_CONFIG").is_some() {
                Some("启用了自定义语音配置，无法确认依赖。")
            } else {
                None
            };
            if let Some(message) = reason {
                row.note = message.into();
            } else if let Ok(files) = standalone(dir, id, &path) {
                row.paths = vec![path.clone(), files[0].path.clone()];
                row.bytes = files.iter().map(|f| f.len).sum();
                row = row.offer(Target::Optional {
                    name: id.into(),
                    dir: Stamp::new(&path)?,
                    files,
                });
            } else {
                row.note = "共享安装包或包含未知文件，不单独移除。".into();
            }
        }
        result.push(row);
    }
    Ok(result)
}
