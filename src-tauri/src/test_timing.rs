use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn sidecar(project: &Path, appendix: &str) -> PathBuf {
    let mut file = project.as_os_str().to_owned();
    file.push(appendix);
    file.into()
}

pub(crate) fn enabled(project: &Path) -> bool {
    sidecar(project, ".perf-enabled").is_file()
}

pub(crate) fn record(project: &Path, event: &str, ms: f64, revision: Option<u64>) {
    if !ms.is_finite() || ms < 0.0 || !enabled(project) {
        return;
    }
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let event = serde_json::json!({"atMs":epoch, "pid":std::process::id(), "event":event, "durationMs":ms, "revision":revision});
    if let Ok(mut output) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(sidecar(project, ".perf.jsonl"))
    {
        let _ = output.write_all(format!("{event}\n").as_bytes());
    }
}
