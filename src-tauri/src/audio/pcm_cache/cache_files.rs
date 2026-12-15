//! Filesystem policy for the project PCM cache. This module knows which
//! files the cache owns, not which consumer or decoder requested them.
use super::{CACHE_BLOCK_FRAMES, FRAME_BYTES, retained};
use crate::live::{Error, Result};
use std::{
    fs::{File, OpenOptions},
    path::Path,
    time::{Duration, SystemTime},
};

pub(super) fn io_error(error: std::io::Error) -> Error {
    Error::new("PCM_CACHE_IO", error.to_string())
}

pub(super) fn lock_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io_error)?;
    ordinary(&file)?;
    Ok(file)
}
fn ordinary(file: &File) -> Result<()> {
    if !file.metadata().map_err(io_error)?.is_file() {
        return Err(Error::new(
            "PCM_CACHE_IO",
            "缓存不是普通文件，无法安全使用。",
        ));
    }
    Ok(())
}
pub(super) fn cache_file(path: &Path) -> Result<Option<File>> {
    let mut options = OpenOptions::new();
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    match options.read(true).open(path) {
        Ok(file) => {
            ordinary(&file)?;
            Ok(Some(file))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

fn cache_stem(stem: &str) -> bool {
    let (hash, block) = stem
        .split_once('-')
        .map_or((stem, None), |(a, b)| (a, Some(b)));
    hash.len() == 64
        && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        && block.is_none_or(|value| value.parse::<u64>().is_ok())
}

pub(super) fn reclaim_blocks(root: &Path, budget: u64, preserve: &Path) -> Result<()> {
    let mut files = Vec::new();
    let mut bytes = 0_u64;
    for entry in root.read_dir().map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name();
        let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".f32le")) else {
            continue;
        };
        if !stem.contains('-')
            || !cache_stem(stem)
            || !entry.file_type().map_err(io_error)?.is_file()
        {
            continue;
        }
        let Ok(info) = entry.metadata() else {
            continue;
        };
        bytes = bytes.saturating_add(info.len());
        if entry.path() != preserve {
            files.push((
                info.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                entry.path(),
                info.len(),
            ));
        }
    }
    files.sort_unstable_by_key(|(used, _, _)| *used);
    for (_, path, length) in files {
        if bytes <= budget {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            bytes -= length;
        }
    }
    Ok(())
}

pub(super) fn maintain_block_budget(root: &Path, published: &Path) -> Result<()> {
    let sweep = lock_file(&root.join("block-budget"))?;
    if sweep.try_lock().is_err() {
        return Ok(());
    }
    if sweep.metadata().map_err(io_error)?.len() != 0
        && sweep
            .metadata()
            .map_err(io_error)?
            .modified()
            .ok()
            .and_then(|time| time.elapsed().ok())
            .is_some_and(|age| age < Duration::from_secs(3))
    {
        return Ok(());
    }
    sweep.set_len(1).map_err(io_error)?;
    sweep.set_modified(SystemTime::now()).map_err(io_error)?;
    if let Some(limit) = crate::project::retention::block_budget(root)? {
        reclaim_blocks(root, limit, published)?;
    }
    Ok(())
}

pub(crate) fn generated_cache_file(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        matches!(extension, "f32le" | "lock" | "peaks" | "peaks-lock") && cache_stem(stem)
    }) || name.starts_with("decode-")
}

pub(crate) fn size(root: &Path) -> Result<u64> {
    if !root.try_exists().map_err(io_error)? {
        return Ok(0);
    }
    let mut bytes = 0;
    for entry in root.read_dir().map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        if entry.file_type().map_err(io_error)?.is_file()
            && generated_cache_file(&entry.file_name().to_string_lossy())
        {
            bytes += entry.metadata().map_err(io_error)?.len();
        }
    }
    Ok(bytes)
}

pub(crate) fn clear(root: &Path) -> Result<u64> {
    if !root.try_exists().map_err(io_error)? {
        if !crate::project::retention::pinned(root) {
            return Ok(0);
        }
        retained::ensure_guard(root)?;
    }
    if !root.symlink_metadata().map_err(io_error)?.is_dir() {
        return Err(Error::new("PCM_CACHE_IO", "缓存目录不可用。"));
    }
    let guard = lock_file(&root.join("guard"))?;
    match guard.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Err(Error::new(
                "PCM_CACHE_BUSY",
                "音频正在准备、试听或导出，请结束操作后重试。",
            ));
        }
        Err(std::fs::TryLockError::Error(error)) => return Err(io_error(error)),
    }
    if let Some(db) = crate::project::retention::database(root) {
        crate::project::retention::disable(&db)?;
    }
    let mut removed = 0;
    for entry in root.read_dir().map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if generated_cache_file(&name) && entry.file_type().map_err(io_error)?.is_file() {
            let bytes = entry.metadata().map_err(io_error)?.len();
            std::fs::remove_file(entry.path()).map_err(io_error)?;
            removed += bytes;
        }
    }
    Ok(removed)
}

pub(super) fn cached_prefix(
    path: &Path,
    required: u64,
    maximum: u64,
) -> Result<Option<(File, u64)>> {
    let Some(file) = cache_file(path)? else {
        return Ok(None);
    };
    let bytes = file.metadata().map_err(io_error)?.len();
    let frames = bytes / FRAME_BYTES;
    let complete_block = frames == maximum || frames.is_multiple_of(CACHE_BLOCK_FRAMES);
    Ok(
        (bytes % FRAME_BYTES == 0 && complete_block && (required..=maximum).contains(&frames))
            .then_some((file, frames)),
    )
}
