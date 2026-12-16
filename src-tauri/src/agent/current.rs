//! A desktop window owns a lease. Stale records from a crashed process are never selected.
use super::*;
use serde_json::{Value, json};
use std::sync::Mutex;

pub fn identity(path: &Path) -> Result<String> {
    let path = path
        .canonicalize()
        .map_err(|_| Error::new("PROJECT_NOT_FOUND", "工程不存在，请重新选择。"))?;
    let meta = path.metadata().map_err(io)?;
    let mut digest = Sha256::new();
    digest.update(path.as_os_str().as_encoded_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        digest.update(meta.dev().to_le_bytes());
        digest.update(meta.ino().to_le_bytes());
    }
    if let Ok(created) = meta.created() {
        digest.update(format!("{created:?}"));
    }
    Ok(hex(&digest.finalize()))
}

struct Lease {
    _record: tempfile::TempPath,
    _lock: tempfile::NamedTempFile,
}

impl Lease {
    fn register(root: &Path, path: &Path) -> Result<Self> {
        let path = path.canonicalize().map_err(io)?;
        let id = identity(&path)?;
        fs::create_dir_all(root).map_err(io)?;
        let lock = tempfile::Builder::new()
            .suffix(".lock")
            .tempfile_in(root)
            .map_err(io)?;
        lock.as_file().lock().map_err(io)?;
        let record = lock.path().with_extension("json");
        write_file(&record, |out| {
            out.write_all(json!({"path":path,"projectId":id}).to_string().as_bytes())
        })?;
        Ok(Self {
            _record: tempfile::TempPath::try_from_path(record).map_err(io)?,
            _lock: lock,
        })
    }
}

#[derive(Default)]
pub(crate) struct Windows(Mutex<BTreeMap<String, Lease>>);
impl Windows {
    pub(crate) fn set(&self, label: &str, path: Option<&Path>) -> Result<()> {
        if cfg!(hatecut_manual_preview) {
            return Ok(());
        }
        let mut map = self.0.lock().unwrap_or_else(|err| err.into_inner());
        map.remove(label);
        if let Some(path) = path {
            let paths = Paths::user()?;
            if paths.manifest().exists() {
                map.insert(
                    label.into(),
                    Lease::register(&paths.root.join("active"), path)?,
                );
            }
        }
        Ok(())
    }
}

fn discover(dir: &Path) -> Result<Value> {
    let mut projects = BTreeMap::new();
    if dir.is_dir() {
        for item in fs::read_dir(dir).map_err(io)? {
            let record = item.map_err(io)?.path();
            if !record.extension().is_some_and(|ext| ext == "json") {
                continue;
            }
            let Ok(lock) = File::open(record.with_extension("lock")) else {
                continue;
            };
            match lock.try_lock_shared() {
                Ok(()) => continue,
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => return Err(io(e)),
            }
            let Ok(bytes) = fs::read(&record) else {
                continue;
            };
            let entry: Value = serde_json::from_slice(&bytes)?;
            if let Some(path) = entry["path"].as_str()
                && let Ok(id) = identity(Path::new(path))
                && entry["projectId"] == id
            {
                projects.insert(path.to_owned(), entry);
            }
        }
    }
    let projects: Vec<_> = projects.into_values().collect();
    let current = if projects.len() == 1 {
        projects.first()
    } else {
        None
    };
    Ok(
        json!({"current":current,"projects":projects,"message":match projects.len(){0=>"请在桌面打开工程。",1=>"已找到当前工程。",_=>"请选择一个工程。"}}),
    )
}
pub fn current() -> Result<Value> {
    discover(&Paths::user()?.root.join("active"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_lifetime_and_project_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let a = dir.join("a.podedit");
        let b = dir.join("b.podedit");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let one = Lease::register(dir, &a).unwrap();
        assert_eq!(
            discover(dir).unwrap()["current"]["projectId"],
            identity(&a).unwrap()
        );
        let two = Lease::register(dir, &b).unwrap();
        assert!(discover(dir).unwrap()["current"].is_null());
        drop(one);
        assert_eq!(
            discover(dir).unwrap()["current"]["projectId"],
            identity(&b).unwrap()
        );
        fs::rename(&a, &b).unwrap();
        assert!(discover(dir).unwrap()["current"].is_null());
        drop(two);
    }
}
