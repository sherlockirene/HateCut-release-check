use crate::{
    live::{Error, Result, Store},
    media::{self, MediaInfo},
    project::files::{ImportMedia, io, is_project_file},
};
use std::{path::PathBuf, sync::Mutex};
use tauri::{Emitter, Manager};

#[derive(Default)]
pub struct PendingProject(Mutex<Option<PathBuf>>);

pub fn open_event<R: tauri::Runtime>(app: &tauri::AppHandle<R>, path: PathBuf) {
    #[cfg(hatecut_manual_preview)]
    if crate::manual_preview::project(&path).is_err() {
        return;
    }
    if is_project_file(&path) && path.is_file() {
        #[cfg(target_os = "macos")]
        crate::startup::project_requested();
        *app.state::<PendingProject>().0.lock().unwrap() = Some(path);
        let _ = app.emit("open-project-file", ());
    }
}

#[tauri::command]
pub fn project_take_open(pending: tauri::State<'_, PendingProject>) -> Option<PathBuf> {
    pending.0.lock().unwrap().take()
}

async fn task<T: Send + 'static>(run: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(run)
        .await
        .map_err(|error| Error::new("PROJECT_IO", error.to_string()))?
}

#[tauri::command]
pub async fn project_probe(input: PathBuf) -> Result<MediaInfo> {
    task(move || media::probe(&input)).await
}

#[tauri::command]
pub async fn project_files(path: PathBuf) -> Result<serde_json::Value> {
    task(move || {
        let info = Store::open(&path)?.project_files()?;
        let mut result = serde_json::to_value(&info)?;
        if info.cache_available {
            result["storageId"] = serde_json::json!(crate::storage::register_project(&path));
        }
        Ok(result)
    })
    .await
}

#[tauri::command]
pub async fn project_save_as(path: PathBuf, output: PathBuf) -> Result<()> {
    task(move || Store::open(&path)?.save_project_as(&output)).await
}

#[tauri::command]
pub async fn project_create_in(
    folder: PathBuf,
    title: String,
    items: Vec<ImportMedia>,
    append: bool,
    retain_playback: Option<bool>,
    cache_budget_mib: Option<u32>,
) -> Result<PathBuf> {
    task(move || {
        #[cfg(hatecut_manual_preview)]
        let folder = {
            let _ = folder;
            crate::manual_preview::projects()?
        };
        Store::create_with_cache(
            &folder,
            &title,
            items,
            append,
            retain_playback.unwrap_or(false),
            cache_budget_mib,
        )
    })
    .await
}

fn intro_demo_resource(app: &tauri::AppHandle) -> tauri::Result<PathBuf> {
    app.path()
        .resolve("intro-demo", tauri::path::BaseDirectory::Resource)
}

#[tauri::command]
pub fn intro_demo_available(app: tauri::AppHandle) -> bool {
    use crate::project::intro_demo;
    intro_demo_resource(&app).is_ok_and(|root| {
        root.join(intro_demo::AUDIO).is_file() && root.join(intro_demo::TIMING).is_file()
    })
}

#[tauri::command]
pub async fn intro_demo_create(app: tauri::AppHandle) -> Result<PathBuf> {
    let resources = intro_demo_resource(&app)
        .map_err(|error| Error::new("DEMO_ASSET_INVALID", error.to_string()))?;
    let folder = app
        .path()
        .app_local_data_dir()
        .map_err(|error| Error::new("DEMO_IO", error.to_string()))?
        .join("Examples");
    task(move || crate::project::intro_demo::create(&folder, &resources)).await
}

#[tauri::command]
pub(crate) async fn project_retain_playback(
    window: tauri::Window,
    path: PathBuf,
    session: u64,
    events: tauri::ipc::Channel<crate::pcm_cache::retained::Progress>,
) -> Result<Option<crate::pcm_cache::retained::Progress>> {
    task(move || {
        let work = crate::project::background::acquire(&path, window.label(), session)?;
        Store::open(&path)?.fill_retained(&work, |value| {
            let _ = events.send(value);
        })
    })
    .await
}

#[tauri::command]
pub async fn project_ingest(path: PathBuf, items: Vec<ImportMedia>, append: bool) -> Result<()> {
    task(move || Store::open(&path)?.ingest_media(items, append)).await
}

#[tauri::command]
pub async fn project_relink(path: PathBuf, folder: PathBuf) -> Result<usize> {
    task(move || Store::open(&path)?.relink_project_media(&folder)).await
}

#[tauri::command]
pub async fn project_reveal(path: PathBuf, cache: bool) -> Result<()> {
    task(move || {
        let store = Store::open(&path)?;
        let path = if cache {
            let cache_path = store.project_files()?.cache_path;
            if !cache_path.is_dir() {
                return Err(Error::new("CACHE_EMPTY", "项目还没有缓存目录。"));
            }
            cache_path
        } else {
            path
        };
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = std::process::Command::new("open");
            if !cache {
                command.arg("-R");
            }
            command
        };
        #[cfg(target_os = "windows")]
        let mut command = {
            let mut command = std::process::Command::new("explorer.exe");
            if !cache {
                command.arg("/select,");
            }
            command
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let mut command = std::process::Command::new("xdg-open");
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let path = if cache {
            path
        } else {
            path.parent().unwrap_or(&path).to_owned()
        };
        command.arg(&path).spawn().map_err(io)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn project_delete_preview(
    window: tauri::Window,
    path: PathBuf,
) -> Result<serde_json::Value> {
    task(move || {
        Ok(serde_json::to_value(Store::home_preview(
            &path,
            window.label(),
        )?)?)
    })
    .await
}

#[tauri::command]
pub async fn project_delete(window: tauri::Window, path: PathBuf, token: String) -> Result<()> {
    task(move || Store::home_delete(&path, window.label(), &token)).await
}

#[tauri::command]
pub async fn project_package(path: PathBuf, output: PathBuf) -> Result<PathBuf> {
    task(move || {
        #[cfg(hatecut_manual_preview)]
        crate::manual_preview::project(&output)?;
        Store::open(&path)?.package_project(&output)
    })
    .await
}

#[tauri::command]
pub async fn project_rename(path: PathBuf, name: String) -> Result<()> {
    task(move || Store::open(&path)?.rename_project(&name)).await
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AudioAction {
    Open,
    Busy { session: u64 },
    Leave { session: u64, pause: bool },
}
#[tauri::command]
pub async fn project_audio(
    window: tauri::Window,
    path: PathBuf,
    action: AudioAction,
) -> Result<serde_json::Value> {
    use crate::project::background;
    task(move || {
        let owner = window.label();
        match action {
            AudioAction::Open => Ok(background::open(&path, owner)?.into()),
            AudioAction::Busy { session } => {
                Ok(background::busy_now(&path, owner, session)?.into())
            }
            AudioAction::Leave { session, pause } => {
                background::leave(&path, owner, session, pause)?;
                Ok(serde_json::Value::Null)
            }
        }
    })
    .await
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn poisoned_pending_slot_is_not_silently_consumed() {
        use std::{panic::AssertUnwindSafe, panic::catch_unwind};
        use tauri::test::{mock_builder, mock_context, noop_assets};

        let app = mock_builder()
            .enable_macos_default_menu(false)
            .manage(PendingProject::default())
            .build(mock_context(noop_assets()))
            .unwrap();
        let state = app.state::<PendingProject>();
        let queued = PathBuf::from("synthetic.podedit");
        assert!(
            catch_unwind(|| {
                let mut slot = state.0.lock().unwrap();
                *slot = Some(queued.clone());
                panic!("synthetic unwind while holding the slot");
            })
            .is_err()
        );

        let take = catch_unwind(AssertUnwindSafe(|| project_take_open(app.state())));
        assert!(take.is_err());
        assert_eq!(
            state.0.lock().unwrap_err().get_ref().as_ref(),
            Some(&queued)
        );
    }
}
