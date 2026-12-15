use super::{Error, Path, PathBuf, Paths, Result, fs, identity, io, progress_file, write_file};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader},
    time::SystemTime,
};

fn thread_id(reference: &str) -> Result<String> {
    let reference = reference.trim();
    let id = if let Some(link) = reference.strip_prefix("thread://") {
        match link.split_once('?') {
            None => link,
            Some((id, "hostId=local")) => id,
            _ => "",
        }
    } else {
        reference
    };
    if id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
    {
        Ok(id.to_ascii_lowercase())
    } else {
        Err(Error::new(
            "INVALID_CODEX_THREAD",
            "请输入本地 Codex 会话链接或会话 ID。",
        ))
    }
}

fn bindings(root: &Path, project: &str) -> PathBuf {
    root.join("debug-sessions").join(project)
}

fn bind(root: &Path, project: &str, reference: &str) -> Result<String> {
    let id = thread_id(reference)?;
    write_file(&bindings(root, project).join(&id), |_| Ok(()))?;
    Ok(id)
}

pub fn bind_session(project: &Path, reference: Option<&str>) -> Result<String> {
    let inferred;
    let reference = if let Some(reference) = reference {
        reference
    } else {
        inferred = std::env::var("CODEX_THREAD_ID").map_err(|_| {
            Error::new(
                "CODEX_THREAD_UNAVAILABLE",
                "未获取当前 Codex 会话，请传入会话链接。",
            )
        })?;
        &inferred
    };
    bind(&Paths::user()?.root, &identity(project)?, reference)
}

fn codex_root() -> Result<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|path| path.join(".codex")))
        .ok_or_else(|| Error::new("AGENT_HOME_UNAVAILABLE", "无法定位 Codex 数据目录。"))
}

fn find_logs(
    directory: &Path,
    depth: u8,
    pending: &mut HashSet<String>,
    logs: &mut HashMap<String, PathBuf>,
) {
    if pending.is_empty() || depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if pending.is_empty() {
            break;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            find_logs(&entry.path(), depth - 1, pending, logs);
        } else if kind.is_file() {
            let filename = entry.file_name();
            let id = filename
                .to_str()
                .filter(|name| name.starts_with("rollout-"))
                .and_then(|name| name.strip_suffix(".jsonl"))
                .and_then(|name| name.get(name.len().checked_sub(36)?..));
            if let Some(id) = id.filter(|id| pending.remove(*id)) {
                logs.insert(id.into(), entry.path());
            }
        }
    }
}

fn session_logs<'a>(
    root: &Path,
    ids: impl IntoIterator<Item = &'a str>,
) -> HashMap<String, PathBuf> {
    let mut pending = ids.into_iter().map(str::to_owned).collect();
    let mut logs = HashMap::new();
    find_logs(&root.join("sessions"), 5, &mut pending, &mut logs);
    find_logs(&root.join("archived_sessions"), 5, &mut pending, &mut logs);
    logs
}

fn session_log(root: &Path, id: &str) -> Result<PathBuf> {
    session_logs(root, [id])
        .remove(id)
        .ok_or_else(|| Error::new("DEBUG_LOG_MISSING", "本机没有找到这条会话的记录文件。"))
}

#[derive(Serialize)]
pub struct DebugFiles {
    progress: bool,
    sessions: Vec<Session>,
}

#[derive(Serialize)]
struct Session {
    id: String,
    title: Option<String>,
    available: bool,
}

#[derive(Deserialize)]
struct IndexEntry {
    id: String,
    thread_name: String,
}

fn files(root: &Path, codex_root: &Path, project: &str) -> Result<DebugFiles> {
    let entries = match fs::read_dir(bindings(root, project)) {
        Ok(entries) => Some(entries),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(io(error)),
    };
    let mut ids: Vec<_> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = thread_id(entry.file_name().to_str()?).ok()?;
            let modified = entry
                .metadata()
                .ok()?
                .modified()
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((id, modified))
        })
        .collect();
    ids.sort_unstable_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
    let logs = session_logs(codex_root, ids.iter().map(|(id, _)| id.as_str()));
    let mut titles = HashMap::new();
    if !ids.is_empty() {
        let known: HashSet<_> = ids.iter().map(|(id, _)| id.as_str()).collect();
        if let Ok(index) = fs::File::open(codex_root.join("session_index.jsonl")) {
            for line in BufReader::new(index)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if let Ok(entry) = serde_json::from_str::<IndexEntry>(&line)
                    && known.contains(entry.id.as_str())
                    && !entry.thread_name.trim().is_empty()
                {
                    titles.insert(entry.id, entry.thread_name);
                }
            }
        }
    }
    Ok(DebugFiles {
        progress: progress_file(root, project).is_file(),
        sessions: ids
            .into_iter()
            .map(|(id, _)| Session {
                title: titles.remove(&id),
                available: logs.contains_key(&id),
                id,
            })
            .collect(),
    })
}

pub fn project_files(project: &Path) -> Result<DebugFiles> {
    super::refresh_progress_export(project)?;
    files(&Paths::user()?.root, &codex_root()?, &identity(project)?)
}

pub fn project_file(project: &Path, session: Option<&str>) -> Result<PathBuf> {
    if session.is_none() {
        super::refresh_progress_export(project)?;
    }
    resolve_file(
        &Paths::user()?.root,
        &codex_root()?,
        &identity(project)?,
        session,
    )
}

fn resolve_file(
    root: &Path,
    codex_root: &Path,
    project: &str,
    session: Option<&str>,
) -> Result<PathBuf> {
    if let Some(reference) = session {
        let id = thread_id(reference)?;
        if !bindings(root, project).join(&id).is_file() {
            return Err(Error::new(
                "DEBUG_SESSION_UNBOUND",
                "该会话未绑定到当前工程。",
            ));
        }
        return session_log(codex_root, &id);
    }
    let file = progress_file(root, project);
    if !file.is_file() {
        return Err(Error::new(
            "DEBUG_PROGRESS_MISSING",
            "该工程还没有 Agent 进度记录。",
        ));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_records_are_scoped_to_project_and_follow_archived_logs() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("agent");
        let codex_root = temp.path().join("codex");
        let first = "10000000-1111-4222-8333-444444444440";
        let second = "10000000-1111-4222-8333-444444444441";
        let archived = codex_root.join("archived_sessions");
        fs::create_dir_all(&archived).unwrap();
        let log = archived.join(format!("rollout-2026-12-12T00-00-00-{first}.jsonl"));
        fs::write(&log, "{}\n").unwrap();
        assert_eq!(
            thread_id(&format!("thread://{first}?hostId=local")).unwrap(),
            first
        );
        assert!(thread_id(&format!("thread://{first}?hostId=cloud")).is_err());
        assert!(thread_id("../sessions").is_err());
        bind(&root, "project-one", first).unwrap();
        bind(&root, "project-one", first).unwrap();
        bind(&root, "project-two", second).unwrap();
        let first_files = files(&root, &codex_root, "project-one").unwrap();
        assert!(!first_files.progress);
        assert_eq!(first_files.sessions.len(), 1);
        assert!(first_files.sessions[0].available);
        assert_eq!(first_files.sessions[0].id, first);
        let second_files = files(&root, &codex_root, "project-two").unwrap();
        assert_eq!(second_files.sessions.len(), 1);
        assert!(!second_files.sessions[0].available);
        assert_eq!(second_files.sessions[0].id, second);
        assert_eq!(session_log(&codex_root, first).unwrap(), log);
        let progress = progress_file(&root, "project-one");
        assert_eq!(
            resolve_file(&root, &codex_root, "project-one", None)
                .unwrap_err()
                .code,
            "DEBUG_PROGRESS_MISSING"
        );
        write_file(&progress, |out| std::io::Write::write_all(out, b"{}")).unwrap();
        assert_eq!(
            resolve_file(&root, &codex_root, "project-one", None).unwrap(),
            progress
        );
        assert_eq!(
            resolve_file(&root, &codex_root, "project-one", Some(first)).unwrap(),
            log
        );
        assert_eq!(
            resolve_file(&root, &codex_root, "project-two", Some(first))
                .unwrap_err()
                .code,
            "DEBUG_SESSION_UNBOUND"
        );
    }
}
