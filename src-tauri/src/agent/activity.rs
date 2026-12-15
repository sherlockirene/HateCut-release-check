//! Short-lived status for project CLI calls, independent of edit transactions.
use super::{Paths, Result, fs, identity, io};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const RETAIN_MS: u64 = 10_000;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Running,
    Complete,
    Failed,
    Stopped,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    Cli,
    Codex,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    id: String,
    command: String,
    source: Source,
    status: Status,
    started_at: u64,
    finished_at: Option<u64>,
    error_code: Option<String>,
}

pub struct Call {
    _lock: tempfile::NamedTempFile,
    path: PathBuf,
    activity: Activity,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn directory(project: &Path) -> Result<PathBuf> {
    Ok(Paths::user()?
        .root
        .join("activity")
        .join(identity(project)?))
}

fn tracked(group: &str, operation: &str) -> bool {
    matches!(
        (group, operation),
        (
            "document",
            "info" | "read" | "find" | "organize" | "correct" | "patch" | "delete-text" | "export"
        ) | ("outline", "read" | "add" | "update" | "remove")
            | ("paragraph", "split" | "join")
            | ("mark", "find" | "add" | "update" | "remove")
            | ("timeline", "document" | "edit" | "compose" | "export")
            | ("wave", "move" | "delete" | "mute" | "export")
            | ("edit", "apply" | "undo" | "redo")
    )
}

impl Call {
    pub fn start(project: &Path, group: &str, operation: &str) -> Option<Self> {
        if !tracked(group, operation) {
            return None;
        }
        let source = if std::env::var_os("CODEX_THREAD_ID").is_some_and(|id| !id.is_empty()) {
            Source::Codex
        } else {
            Source::Cli
        };
        Self::open(
            &directory(project).ok()?,
            format!("{group} {operation}"),
            source,
        )
        .ok()
    }

    fn open(dir: &Path, command: String, source: Source) -> Result<Self> {
        fs::create_dir_all(dir).map_err(io)?;
        // Also prune in CLI-only workflows, where no desktop reader is running.
        let _ = scan(dir);
        let lock = tempfile::Builder::new()
            .prefix("call-")
            .suffix(".lock")
            .tempfile_in(dir)
            .map_err(io)?;
        lock.as_file().lock().map_err(io)?;
        let id = lock
            .path()
            .file_stem()
            .expect("call filename")
            .to_string_lossy()
            .into_owned();
        let call = Self {
            path: lock.path().with_extension("json"),
            _lock: lock,
            activity: Activity {
                id,
                command,
                source,
                status: Status::Running,
                started_at: now_ms(),
                finished_at: None,
                error_code: None,
            },
        };
        call.publish()?;
        Ok(call)
    }

    fn publish(&self) -> Result<()> {
        let mut file =
            tempfile::NamedTempFile::new_in(self.path.parent().expect("activity directory"))
                .map_err(io)?;
        serde_json::to_writer(file.as_file_mut(), &self.activity)?;
        file.persist(&self.path)
            .map_err(|failure| io(failure.error))?;
        Ok(())
    }

    pub fn finish(mut self, error_code: Option<&str>) {
        self.activity.status = if error_code.is_some() {
            Status::Failed
        } else {
            Status::Complete
        };
        self.activity.error_code = error_code.map(str::to_owned);
        self.activity.finished_at = Some(now_ms());
        let _ = self.publish();
    }
}

fn read(path: &Path) -> Option<Activity> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub(crate) fn running(lock: &Path) -> Result<bool> {
    match File::open(lock) {
        Ok(file) => match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(fs::TryLockError::WouldBlock) => Ok(true),
            Err(fs::TryLockError::Error(error)) => Err(io(error)),
        },
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io(error)),
    }
}

// A deletion preflight only observes locks, never prunes activity records.
pub(crate) fn project_busy(project: &Path) -> Result<bool> {
    let dir = directory(project)?;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(io(e)),
    };
    for item in entries {
        let entry = item.map_err(io)?;
        if entry.path().extension().is_some_and(|ext| ext == "lock")
            && entry.file_type().map_err(io)?.is_file()
            && running(&entry.path())?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn scan(dir: &Path) -> Result<Vec<Activity>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(io(error)),
    };
    let now = now_ms();
    let mut actions = Vec::new();
    for entry in entries {
        let path = entry.map_err(io)?.path();
        if !path.extension().is_some_and(|ext| ext == "json") {
            continue;
        }
        let Some(mut activity) = read(&path) else {
            continue;
        };
        let lock = path.with_extension("lock");
        if matches!(activity.status, Status::Running) && !running(&lock)? {
            // The writer may have published its result just before releasing the lock.
            let Some(latest) = read(&path) else { continue };
            activity = latest;
            if matches!(activity.status, Status::Running) {
                activity.status = Status::Stopped;
            }
        }
        if !matches!(activity.status, Status::Running)
            && now.saturating_sub(activity.finished_at.unwrap_or(activity.started_at)) >= RETAIN_MS
        {
            let _ = fs::remove_file(path);
            let _ = fs::remove_file(lock);
            continue;
        }
        actions.push(activity);
    }
    actions.sort_by(|a, b| (&a.started_at, &a.id).cmp(&(&b.started_at, &b.id)));
    Ok(actions)
}

pub fn project_activity(project: &Path) -> Result<Vec<Activity>> {
    scan(&directory(project)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_calls_keep_independent_lifetimes_and_failures() {
        let root = tempfile::tempdir().unwrap();
        let one = root.path().join("one");
        let two = root.path().join("two");
        let read = Call::open(&one, "document read".into(), Source::Cli).unwrap();
        let export = Call::open(&one, "timeline export".into(), Source::Codex).unwrap();
        assert!(scan(&two).unwrap().is_empty());
        assert!(
            scan(&one)
                .unwrap()
                .iter()
                .all(|call| matches!(call.status, Status::Running))
        );
        read.finish(None);
        let actions = scan(&one).unwrap();
        assert!(
            actions
                .iter()
                .any(|call| matches!(call.status, Status::Complete))
        );
        assert!(
            actions
                .iter()
                .any(|call| matches!(call.status, Status::Running))
        );
        export.finish(Some("OUTPUT_EXISTS"));
        assert!(
            scan(&one)
                .unwrap()
                .iter()
                .any(|call| matches!(call.status, Status::Failed)
                    && call.error_code.as_deref() == Some("OUTPUT_EXISTS"))
        );
    }

    #[test]
    fn released_lock_without_result_is_interrupted() {
        let dir = tempfile::tempdir().unwrap();
        let call = Call::open(dir.path(), "document organize".into(), Source::Cli).unwrap();
        drop(call);
        assert!(matches!(
            scan(dir.path()).unwrap()[0].status,
            Status::Stopped
        ));
    }
}
