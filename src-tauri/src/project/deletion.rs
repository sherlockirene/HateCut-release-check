//! Only the project database is supplied by the caller. Resolve the deletion
//! boundary again on confirmation, never from a client-provided directory.
use super::{
    background::{self, Maintenance, Work},
    error::{Error, Result},
    files::{io, is_project_file},
    store::Store,
};
use crate::{
    agent, pcm_cache,
    storage::{self, Stamp},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs::{self, File},
    path::{Component, Path, PathBuf},
};

#[derive(Serialize)]
pub struct DeletePreview {
    pub directory: bool,
    pub target: PathBuf,
    pub token: String,
}

fn unsafe_path() -> Error {
    Error::new(
        "PROJECT_PATH",
        "项目路径异常或含重定向，未删除。请在访达中检查原项目。",
    )
}
fn stale() -> Error {
    Error::new(
        "PROJECT_CHANGED",
        "项目或目录内容已变化，未删除。请取消后重新确认。",
    )
}
fn busy() -> Error {
    Error::new(
        "PROJECT_BUSY",
        "项目正在使用，请关闭项目并等待语音、试听或导出任务完成。",
    )
}

// A non-clobbering rename in the same directory preserves the file identity.
// A Save As or a copy in a directory with the same name must not inherit it.
fn file_id(file: &Path) -> Result<String> {
    let meta = fs::symlink_metadata(file).map_err(io)?;
    #[cfg(unix)]
    let key = (meta.dev(), meta.ino());
    #[cfg(not(unix))]
    let key = ();
    Ok(format!("{key:?}:{:?}", meta.created().ok()))
}

pub(super) fn record_origin(db: &Connection, staged: &Path, folder: Option<&Path>) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_folder_origin (
        id INTEGER PRIMARY KEY CHECK(id=1), folder TEXT NOT NULL, file TEXT NOT NULL
    )",
    )?;
    if let Some(folder) = folder {
        db.execute(
            "INSERT INTO project_folder_origin VALUES(1,?1,?2)",
            [agent::identity(folder)?, file_id(staged)?],
        )?;
    }
    Ok(())
}

fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => Err(unsafe_path()),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io(e)),
    }
}

fn sidecars(path: &Path) -> [PathBuf; 3] {
    ["-shm", "-wal", "-journal"].map(|suffix| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    })
}

pub(super) fn local_path(input: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(input).map_err(io)?;
    // macOS provides /tmp and /var as system aliases of /private/{tmp,var}.
    #[cfg(target_os = "macos")]
    let path = if path.starts_with("/tmp") || path.starts_with("/var") {
        Path::new("/private").join(path.strip_prefix("/").map_err(|_| unsafe_path())?)
    } else {
        path
    };
    Ok(path)
}

fn checked(input: &Path) -> Result<PathBuf> {
    if input.components().any(|c| c == Component::ParentDir) || !is_project_file(input) {
        return Err(unsafe_path());
    }
    let path = local_path(input)?;
    #[cfg(hatecut_manual_preview)]
    crate::manual_preview::project(&path)?;
    storage::check(&path)?;
    Stamp::ordinary(&path)?;
    for sidecar in sidecars(&path) {
        if present(&sidecar)? {
            Stamp::ordinary(&sidecar)?;
        }
    }
    let cache = pcm_cache::directory(&path);
    if present(&cache)? && !cache.is_dir() {
        return Err(unsafe_path());
    }
    Ok(path)
}

fn lock_if_present(path: &Path) -> Result<Option<File>> {
    if !present(path)? {
        return Ok(None);
    }
    let stamp = Stamp::ordinary(path)?;
    let f = File::open(path).map_err(io)?;
    f.try_lock().map_err(|_| busy())?;
    stamp.verify()?;
    Ok(Some(f))
}

fn generated(name: &str) -> bool {
    pcm_cache::generated_cache_file(name)
        && name
            .strip_prefix("decode-")
            .is_none_or(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_alphanumeric()))
}

fn cache_files(root: &Path) -> Result<(bool, Vec<Stamp>)> {
    let mut known = true;
    let mut files = Vec::new();
    if present(root)? {
        for entry in fs::read_dir(root).map_err(io)? {
            let file = entry.map_err(io)?.path();
            let Some(name) = file.file_name().and_then(|s| s.to_str()) else {
                known = false;
                continue;
            };
            if generated(name) {
                files.push(Stamp::ordinary(&file)?);
            } else if !matches!(
                name,
                "guard" | "block-budget" | "background-waveform.lock" | "background-pcm.lock"
            ) || !fs::symlink_metadata(&file).map_err(io)?.is_file()
            {
                known = false;
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((known, files))
}

// Before ownership metadata existed, creation guaranteed this exact layout.
// Do not inspect the contents of an arbitrary sibling directory to infer ownership.
fn legacy_layout(db: &Connection, file: &Path, cache_known: bool) -> Result<bool> {
    if !cache_known || !db.table_exists(None, "project_title")? {
        return Ok(false);
    }
    let title: Option<String> = db
        .query_row("SELECT name FROM project_title WHERE id=1", [], |r| {
            r.get(0)
        })
        .optional()?;
    if title.is_none_or(|s| {
        file.file_stem() != Some(std::ffi::OsStr::new(&s.replace(['/', '\\', ':'], "-")))
    }) {
        return Ok(false);
    }
    let folder = file.parent().ok_or_else(unsafe_path)?;
    let cache = pcm_cache::directory(file);
    for entry in fs::read_dir(folder).map_err(io)? {
        let item = entry.map_err(io)?.path();
        if item == file || item == cache {
            continue;
        }
        if item != folder.join(".DS_Store")
            && item != file.with_extension("speech.lock")
            && !sidecars(file).contains(&item)
        {
            return Ok(false);
        }
        if !fs::symlink_metadata(item).map_err(io)?.is_file() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn protected(folder: &Path) -> Result<bool> {
    let home = std::env::home_dir()
        .ok_or_else(unsafe_path)?
        .canonicalize()
        .map_err(io)?;
    let scope = folder.canonicalize().map_err(io)?;
    #[cfg(unix)]
    if let Some(parent) = scope.parent()
        && fs::metadata(parent).map_err(io)?.dev() != fs::metadata(&scope).map_err(io)?.dev()
    {
        return Ok(true);
    }
    if home.starts_with(&scope) || scope.parent().and_then(Path::parent).is_none() {
        return Ok(true);
    }
    if [
        "Desktop",
        "Downloads",
        "Documents",
        "Music",
        "Movies",
        "Pictures",
        "Public",
        "Applications",
    ]
    .iter()
    .any(|name| scope == home.join(name))
    {
        return Ok(true);
    }
    if [
        "Library", ".config", ".local", ".codex", ".Trash", ".ssh", ".git",
    ]
    .iter()
    .any(|name| scope.starts_with(home.join(name)))
    {
        return Ok(true);
    }
    if let Some(dir) = std::env::var_os("CODEX_HOME").and_then(|name| fs::canonicalize(name).ok())
        && (dir.starts_with(&scope) || scope.starts_with(dir))
    {
        return Ok(true);
    }
    Ok(scope.starts_with("/System")
        || scope.starts_with("/Library")
        || scope.starts_with("/Applications"))
}

// Inventory names and identities only; never read media, follow links or cross
// filesystem boundaries. A nested project makes this a shared folder.
fn inventory(root: &Path, project: &Path, digest: &mut Sha256, live: bool) -> Result<bool> {
    let cache = pcm_cache::directory(project);
    let mut dirs = vec![root.to_owned()];
    #[cfg(unix)]
    let device = fs::symlink_metadata(root).map_err(io)?.dev();
    let sidecars = sidecars(project);
    while let Some(dir) = dirs.pop() {
        storage::check(&dir)?;
        let mut items = fs::read_dir(dir)
            .map_err(io)?
            .map(|r| r.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(io)?;
        items.sort();
        for p in items {
            if p == project {
                continue;
            }
            // A live decoder can atomically publish a block during the preview.
            // Only our direct, ordinary cache outputs are volatile. Unknown
            // entries, subdirectories, symlinks and outside files remain bound.
            if live
                && p.parent() == Some(cache.as_path())
                && p.file_name().and_then(|f| f.to_str()).is_some_and(|name| {
                    generated(name)
                        || matches!(
                            name,
                            "guard"
                                | "background-waveform.lock"
                                | "background-pcm.lock"
                                | "block-budget"
                        )
                })
            {
                if present(&p)? {
                    Stamp::ordinary(&p)?;
                }
                continue;
            }
            let m = fs::symlink_metadata(&p).map_err(io)?;
            #[cfg(unix)]
            if m.dev() != device {
                return Ok(false);
            }
            if is_project_file(&p) || p.file_name().is_some_and(|n| n == ".git" || n == ".codex") {
                return Ok(false);
            }
            if m.is_dir() {
                dirs.push(p.clone());
            }
            if sidecars.contains(&p) {
                continue;
            }
            digest.update(p.as_os_str().as_encoded_bytes());
            if live && p == cache && m.is_dir() {
                digest.update(file_id(&p)?.as_bytes());
                continue;
            }
            digest.update(format!(
                "{:?}:{:?}:{}",
                m.file_type(),
                m.modified().ok(),
                m.len()
            ));
            #[cfg(unix)]
            digest.update(m.ino().to_le_bytes());
        }
    }
    Ok(true)
}

struct Pending {
    preview: DeletePreview,
    files: Vec<Stamp>,
    database: Stamp,
    target: Stamp,
    _db: Connection,
    _locks: [Option<File>; 2],
}

fn ensure_detached(path: &Path) -> Result<()> {
    let id = agent::identity(path)?;
    if agent::activity::project_busy(path)?
        || agent::current()?["projects"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["projectId"] == id))
    {
        return Err(busy());
    }
    Ok(())
}

// Live previews are used only for the returning window's own background job.
// The displayed target, project identity, all non-generated inventory and the
// initial change number remain bound through the final exclusive transaction.
type Live<'a> = (u64, Option<u64>, &'a Work);
fn prepare(input: &Path, applying: bool, live: Option<Live<'_>>) -> Result<Pending> {
    let path = checked(input)?;
    let folder = path.parent().ok_or_else(unsafe_path)?;
    let id = agent::identity(&path)?;
    let root_id = agent::identity(folder)?;
    ensure_detached(&path)?;
    let cache = pcm_cache::directory(&path);
    let reading = live.is_some() && !applying;
    let locks = if reading {
        [None, None]
    } else {
        [
            lock_if_present(&path.with_extension("speech.lock"))?,
            lock_if_present(&cache.join("guard"))?,
        ]
    };
    let access = if reading {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let db = Connection::open_with_flags(&path, access | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    db.busy_timeout(std::time::Duration::ZERO)?;
    let version: u32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version > super::store::TIMELINE_SCHEMA {
        return Err(Error::new(
            "PROJECT_SCHEMA_UNSUPPORTED",
            "此工程需要更新的编辑器版本。",
        ));
    }
    if applying {
        // Fold outstanding WAL pages into the recovered database, or fail if busy.
        db.pragma_update(None, "journal_mode", "DELETE")?;
    }
    db.execute_batch(if reading { "BEGIN" } else { "BEGIN EXCLUSIVE" })?;
    let snapshot = Store::read(&db)?.current;
    let (known, mut files) = cache_files(&cache)?;
    if snapshot
        .assets
        .iter()
        .any(|asset| asset.path.starts_with(&cache))
    {
        files.clear();
    }
    let database = Stamp::ordinary(&path)?;
    let owned = path.extension().is_some_and(|e| e == "podedit")
        && path.file_stem() == folder.file_name()
        && !protected(folder)?
        && if db.table_exists(None, "project_folder_origin")? {
            let origin: Option<(String, String)> = db
                .query_row(
                    "SELECT folder,file FROM project_folder_origin WHERE id=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            origin == Some((root_id.clone(), file_id(&path)?))
        } else {
            snapshot.draft.main_sequence.is_some() && legacy_layout(&db, &path, known)?
        };
    let mut hash = Sha256::new();
    hash.update(id.as_bytes());
    hash.update(root_id.as_bytes());
    let prefix = if let Some((serial, before, work)) = live {
        let from = before.unwrap_or(snapshot.change);
        if !work.accepts(from, snapshot.change) {
            return Err(stale());
        }
        hash.update(serial.to_le_bytes());
        hash.update(from.to_le_bytes());
        format!("audio:{serial}:{from}:")
    } else {
        hash.update(snapshot.change.to_le_bytes());
        String::new()
    };
    let folder_stamp = Stamp::new(folder)?;
    let directory = owned && inventory(folder, &path, &mut hash, live.is_some())?;
    if id != agent::identity(&path)? || root_id != agent::identity(folder)? {
        return Err(stale());
    }
    hash.update([u8::from(directory)]);
    if !directory && live.is_none() {
        for stamp in &files {
            hash.update(format!("{stamp:?}"));
        }
    }
    let target = if directory {
        folder.to_owned()
    } else {
        path.clone()
    };
    let token = prefix
        + &hash
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
    Ok(Pending {
        target: if directory {
            folder_stamp
        } else {
            database.clone()
        },
        database,
        preview: DeletePreview {
            directory,
            target,
            token,
        },
        files,
        _db: db,
        _locks: locks,
    })
}

fn apply(path: &Path, token: &str, mover: impl FnOnce(&Stamp) -> Result<()>) -> Result<()> {
    if Store::preview_delete(path)?.token != token {
        return Err(stale());
    }
    move_locked(prepare(path, true, None)?, token, mover)
}

fn move_locked(
    locked: Pending,
    token: &str,
    mover: impl FnOnce(&Stamp) -> Result<()>,
) -> Result<()> {
    if locked.preview.token != token {
        return Err(stale());
    }
    locked.database.verify()?;
    locked.target.verify()?;
    mover(&locked.target)?;
    if !locked.preview.directory {
        // If another process replaced a cache file, keep it. The selected project
        // has already reached Trash; never retry the move against a changed path.
        for file in &locked.files {
            let _ = file.unlink();
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn trash(stamp: &Stamp) -> Result<()> {
    let target = &stamp.path;
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let path = NSString::from_str(target.to_str().ok_or_else(unsafe_path)?);
    let url = NSURL::fileURLWithPath_isDirectory(&path, target.is_dir());
    let reference = url.fileReferenceURL().ok_or_else(stale)?;
    // Resolve a file reference first, then recheck the previously confirmed
    // identity. A late rename cannot redirect Trash to a replacement path.
    stamp.verify()?;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&reference, None)
        .map_err(|_| {
            Error::new(
                "PROJECT_TRASH",
                "无法移到废纸篓，已保留项目。请检查磁盘和文件权限。",
            )
        })
}

#[cfg(not(target_os = "macos"))]
fn trash(_: &Stamp) -> Result<()> {
    Err(Error::new("PROJECT_TRASH", "当前系统不支持移到废纸篓。"))
}

fn wait_for_readers<T>(mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1200);
    loop {
        match attempt() {
            Err(e) if matches!(e.code, "PCM_CACHE_BUSY" | "PROJECT_BUSY") => {
                if std::time::Instant::now() >= until {
                    return Err(background::timeout());
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            result => return result,
        }
    }
}

fn confirmed(
    path: &Path,
    owner: &str,
    token: &str,
    mover: impl FnOnce(&Stamp) -> Result<()>,
) -> Result<()> {
    let path = checked(path)?;
    let guard = Maintenance::lock(&path, owner)?;
    if !token.starts_with("audio:") {
        return apply(&path, token, mover);
    }
    let mut parts = token.split(':').skip(1);
    let serial = parts.next().and_then(|v| v.parse().ok());
    let before = parts.next().and_then(|v| v.parse().ok());
    if serial != Some(guard.serial) || guard.serial == 0 || before.is_none() {
        return Err(stale());
    }
    let live = Some((guard.serial, before, guard.work()));
    if prepare(&path, false, live)?.preview.token != token {
        return Err(stale());
    }
    guard.stop(std::time::Instant::now() + background::LIMIT)?;
    let locked = wait_for_readers(|| {
        guard.verify(&path)?;
        prepare(&path, true, live)
    })?;
    move_locked(locked, token, mover)
}

impl Store {
    pub(crate) fn home_preview(path: &Path, owner: &str) -> Result<DeletePreview> {
        let path = checked(path)?;
        if let Some((serial, work)) = background::preview(&path, owner)? {
            return Ok(prepare(&path, false, Some((serial, None, &work)))?.preview);
        }
        wait_for_readers(|| Self::preview_delete(&path))
    }

    pub(crate) fn home_delete(path: &Path, owner: &str, token: &str) -> Result<()> {
        confirmed(path, owner, token, trash)
    }

    pub(crate) fn home_clear(path: &Path, owner: &str) -> Result<u64> {
        let path = checked(path)?;
        let guard = Maintenance::lock(&path, owner)?;
        ensure_detached(&path)?;
        guard.stop(std::time::Instant::now() + background::LIMIT)?;
        wait_for_readers(|| {
            guard.verify(&path)?;
            ensure_detached(&path)?;
            let _speech = lock_if_present(&path.with_extension("speech.lock"))?;
            let cache = pcm_cache::directory(&path);
            if !present(&cache)? || !present(&cache.join("guard"))? {
                if !Store::open(&path)?.retain_playback()? {
                    return if present(&cache)? {
                        Err(unsafe_path())
                    } else {
                        Ok(0)
                    };
                }
                pcm_cache::retained::ensure_guard(&cache)?;
            }
            let _pcm = lock_if_present(&cache.join("guard"))?.ok_or_else(unsafe_path)?;
            let snapshot = Store::open(&path)?.snapshot()?;
            if snapshot.assets.iter().any(|a| {
                a.path.starts_with(&cache)
                    || a.path.canonicalize().is_ok_and(|p| p.starts_with(&cache))
            }) {
                return Err(unsafe_path());
            }
            let (_, files) = cache_files(&cache)?;
            guard.verify(&path)?;
            super::retention::disable(&path)?;
            let mut bytes = 0;
            for file in files {
                file.unlink()?;
                bytes += file.len;
            }
            Ok(bytes)
        })
    }

    pub fn preview_delete(path: &Path) -> Result<DeletePreview> {
        Ok(prepare(path, false, None)?.preview)
    }
    pub fn delete_confirmed(path: &Path, token: &str) -> Result<()> {
        apply(path, token, trash)
    }
}

#[cfg(test)]
mod tests;
