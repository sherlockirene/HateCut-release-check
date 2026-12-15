// Bound the recent-project registry. Only validated project_files queries issue
// handles. The selection API never takes a database or cache path from the view.
use super::{
    selection::{Row, Stamp, Target, stale},
    *,
};
use crate::{live::Store, pcm_cache, project::files::is_project_file};
use std::{
    collections::VecDeque,
    fs::File,
    hash::{BuildHasher, RandomState},
    sync::Mutex,
};

pub(super) const LIMIT: usize = 256;
static KNOWN: Mutex<VecDeque<(String, PathBuf)>> = Mutex::new(VecDeque::new());

pub(crate) fn register_project(path: &Path) -> Option<String> {
    if !path.is_absolute()
        || !is_project_file(path)
        || check(path).is_err()
        || fs::canonicalize(path).ok()?.as_path() != path
    {
        return None;
    }
    let mut known = KNOWN.lock().ok()?;
    let id = known
        .iter()
        .find(|(_, p)| p == path)
        .map(|(key, _)| key.clone())
        .unwrap_or_else(|| format!("project:{:016x}", RandomState::new().hash_one(path)));
    known.retain(|(_, p)| p != path);
    if known.len() >= LIMIT {
        known.pop_front();
    }
    known.push_back((id.clone(), path.into()));
    Some(id)
}

fn generated(root: &Path) -> Result<Vec<Stamp>> {
    check(root)?;
    let mut files = vec![];
    for entry in fs::read_dir(root).map_err(failed)? {
        let path = entry.map_err(failed)?.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !pcm_cache::generated_cache_file(name) {
            continue;
        }
        if let Some(tail) = name.strip_prefix("decode-")
            && (tail.len() != 6 || !tail.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            continue;
        }
        files.push(Stamp::ordinary(&path)?);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}
fn media(store: &Store, root: &Path) -> Result<Vec<Stamp>> {
    let mut sources = Vec::new();
    for asset in store.snapshot()?.assets {
        check(&asset.path)?;
        if fs::canonicalize(&asset.path)
            .map_err(failed)?
            .starts_with(root)
            || !asset.path.is_file()
            || File::open(&asset.path).is_err()
        {
            return Err(stale());
        }
        sources.push(Stamp::new(&asset.path)?);
    }
    if sources.is_empty() {
        return Err(stale());
    }
    Ok(sources)
}
fn guard_file(guard: &Stamp) -> Result<File> {
    guard.verify()?;
    let file = File::open(&guard.path).map_err(failed)?;
    file.try_lock().map_err(|_| {
        Error::new(
            "PCM_CACHE_BUSY",
            "项目正在准备音频、试听或导出，请稍后重试。",
        )
    })?;
    guard.verify()?;
    Ok(file)
}

pub(super) fn lock(db: &Stamp, sources: &[Stamp], guard: &Stamp, files: &[Stamp]) -> Result<File> {
    let file = guard_file(guard)?;
    db.verify()?;
    let root = pcm_cache::directory(&db.path);
    if generated(&root)? != files || media(&Store::open(&db.path)?, &root)? != sources {
        return Err(stale());
    }
    Ok(file)
}

fn row(id: &str, path: &Path, home: &Path) -> Result<Option<Row>> {
    check(path)?;
    let root = pcm_cache::directory(path);
    check(&root)?;
    if !root.is_dir() {
        return Ok(None);
    }
    let app = home.join("Library/Application Support").join(ID);
    let internal = path.starts_with(&app)
        || path.starts_with(home.join(".local/share/podcast-desktop"))
        || ["Caches", "WebKit", "HTTPStorages", "Logs"]
            .iter()
            .any(|dir| {
                [ID, "podcast-desktop"]
                    .iter()
                    .any(|ns| path.starts_with(home.join("Library").join(dir).join(ns)))
            });
    if internal {
        return Ok(None);
    }
    let files = generated(&root)?;
    let bytes = files.iter().map(|f| f.len).sum();
    if bytes == 0 {
        return Ok(None);
    }
    let store = Store::open(path)?;
    let info = store.project_files()?;
    let name = info.title.unwrap_or_else(|| {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    let mut row = Row::info(
        id,
        &name,
        "清理试听音频和波形，关闭本项目全量缓存，之后按需重建。保留剪辑和逐字稿。",
        vec![root.clone()],
        bytes,
    );
    let Ok(sources) = media(&store, &root) else {
        row.note = "原始素材不全或无法读取，暂不清理项目缓存。".into();
        return Ok(Some(row));
    };
    let guard = Stamp::ordinary(&root.join("guard"))?;
    if guard_file(&guard).is_err() {
        row.note = "正在使用项目缓存，请待试听、导出或处理结束。".into();
        return Ok(Some(row));
    }
    Ok(Some(row.offer(Target::Project {
        database: Stamp::new(path)?,
        sources,
        guard,
        files,
    })))
}

pub(super) fn rows(ids: &[String], home: &Path) -> Result<Vec<Row>> {
    let known = KNOWN.lock().map_err(|_| busy())?.clone();
    let mut seen = HashSet::new();
    let mut rows = vec![];
    for id in ids.iter().filter(|id| seen.insert(id.as_str())) {
        let Some((_, path)) = known.iter().find(|(key, _)| key == id) else {
            continue;
        };
        match row(id, path, home) {
            Ok(Some(item)) => rows.push(item),
            Ok(None) => {}
            Err(_) => rows.push(Row::info(
                id,
                &path.file_stem().unwrap_or_default().to_string_lossy(),
                "无法确认项目、缓存或原始素材状态，仅展示。",
                vec![],
                0,
            )),
        }
    }
    Ok(rows)
}
