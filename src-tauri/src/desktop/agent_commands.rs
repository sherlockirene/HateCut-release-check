use crate::speech::performance::Action as PerformanceAction;
use crate::{
    agent,
    live::{Error, Result},
};
use std::path::PathBuf;
use tauri_plugin_clipboard_manager::ClipboardExt;

#[tauri::command]
pub async fn connect_codex() -> Result<agent::Status> {
    tauri::async_runtime::spawn_blocking(|| agent::install(&agent::bundled_cli()?))
        .await
        .map_err(|error| Error::new("AGENT_INSTALL_IO", error.to_string()))?
}

#[tauri::command]
pub async fn copy_codex_handoff(app: tauri::AppHandle, path: PathBuf) -> Result<()> {
    let handoff = tauri::async_runtime::spawn_blocking(move || agent::handoff(&path))
        .await
        .map_err(|error| Error::new("AGENT_INSTALL_IO", error.to_string()))??;
    app.clipboard()
        .write_text(handoff.prompt)
        .map_err(|error| Error::new("AGENT_CLIPBOARD", format!("无法复制工程提示：{error}")))
}

#[tauri::command]
pub(crate) fn active_project(
    window: tauri::Window,
    windows: tauri::State<'_, agent::Windows>,
    path: Option<PathBuf>,
) -> Result<()> {
    windows.set(window.label(), path.as_deref())
}

#[tauri::command]
pub async fn project_cli_activity(path: PathBuf) -> Result<Vec<agent::activity::Activity>> {
    #[cfg(hatecut_manual_preview)]
    crate::manual_preview::project(&path)?;
    tauri::async_runtime::spawn_blocking(move || agent::activity::project_activity(&path))
        .await
        .map_err(|error| Error::new("AGENT_ACTIVITY_IO", error.to_string()))?
}

fn require_dev() -> Result<()> {
    require_enabled(tauri::is_dev())
}

fn require_enabled(enabled: bool) -> Result<()> {
    if enabled {
        Ok(())
    } else {
        Err(Error::new(
            "DEV_MODE_REQUIRED",
            "此功能仅在开发模式下可用。",
        ))
    }
}

#[tauri::command]
pub(crate) fn speech_performance(
    app: tauri::AppHandle,
    path: PathBuf,
    action: PerformanceAction,
) -> Result<crate::speech::performance::Report> {
    require_enabled(crate::speech::performance::available())?;
    let report = crate::speech::performance::snapshot(&path, action);
    if matches!(action, PerformanceAction::Copy) {
        app.clipboard()
            .write_text(report.text())
            .map_err(|_| Error::new("SPEECH_CLIPBOARD", "无法复制性能统计，请重试。"))?;
    }
    Ok(report)
}

async fn debug_task<T: Send + 'static>(
    task: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    require_dev()?;
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| Error::new("AGENT_DEBUG_IO", error.to_string()))?
}

#[tauri::command]
pub async fn agent_debug_files(path: PathBuf) -> Result<agent::debug::DebugFiles> {
    debug_task(move || agent::debug::project_files(&path)).await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DebugAction {
    Open,
    CopyPath,
}

#[tauri::command]
pub async fn agent_debug_action(
    app: tauri::AppHandle,
    path: PathBuf,
    session: Option<String>,
    action: DebugAction,
) -> Result<()> {
    let text = debug_task(move || {
        let file = agent::debug::project_file(&path, session.as_deref())?;
        match action {
            DebugAction::Open => {
                open_debug_file(&file)?;
                Ok(None)
            }
            DebugAction::CopyPath => file
                .into_os_string()
                .into_string()
                .map(Some)
                .map_err(|_| Error::new("AGENT_DEBUG_IO", "文件路径含有无法复制的字符。")),
        }
    })
    .await?;
    if let Some(text) = text {
        app.clipboard()
            .write_text(text)
            .map_err(|error| Error::new("AGENT_CLIPBOARD", format!("无法复制文件路径：{error}")))?;
    }
    Ok(())
}

fn open_debug_file(file: &std::path::Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg("-t");
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("notepad.exe");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = std::process::Command::new("xdg-open");

    command
        .arg(file)
        .spawn()
        .map_err(|error| Error::new("AGENT_DEBUG_IO", format!("无法打开记录：{error}")))?;
    Ok(())
}

#[cfg(test)]
#[test]
fn speech_performance_preview_keeps_agent_files_developer_only() {
    let dev = tauri::is_dev();
    assert_eq!(require_dev().is_ok(), dev);
    assert_eq!(
        require_enabled(crate::speech::performance::available()).is_ok(),
        dev || cfg!(feature = "speech-perf-preview")
    );
}
