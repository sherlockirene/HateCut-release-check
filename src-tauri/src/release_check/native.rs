use super::*;
use crate::{components, github, updates};
use std::sync::{Mutex, OnceLock};
use tauri::ipc::Channel;

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};

pub(crate) struct Probe(Mutex<Option<Session>>);

static SCRATCH: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn scratch() -> Result<&'static Path> {
    SCRATCH.get().map(PathBuf::as_path).ok_or_else(boundary)
}

impl Probe {
    pub(crate) fn start(config: &tauri::Config) -> Result<Self> {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        // The earlier network-denied mount check only needs the Home banner.
        // No request, scratch store, or OTA probe can run in that lane.
        if config.identifier == BUNDLE_ID
            && args.is_empty()
            && std::env::var("HATECUT_INTEL_HOME_SMOKE").as_deref() == Ok("1")
        {
            return Ok(Self(Mutex::new(None)));
        }
        let arg = (args.len() == 1).then(|| args[0].to_str()).flatten();
        let exe = std::env::current_exe().map_err(|_| boundary())?;
        let session = Session::open(&exe, &config.identifier, arg)?;
        if github::UPDATE_REPO.is_empty()
            || github::COMPONENT_REPO.is_empty()
            || (CURRENT != session.request.from && CURRENT != session.request.to)
        {
            return Err(state());
        }
        SCRATCH.set(session.root.clone()).map_err(|_| state())?;
        Ok(Self(Mutex::new(Some(session))))
    }

    pub(crate) async fn home(&self, app: tauri::AppHandle) {
        let session = self.0.lock().ok().and_then(|mut session| session.take());
        let Some(session) = session else {
            return;
        };
        let result = if CURRENT == session.request.to && session.request.mode == Mode::Update {
            session.verify_project(ARCH).map(|_| "restart")
        } else if CURRENT == session.request.from {
            accept_a(&session, app.clone()).await
        } else {
            Err(state())
        };
        let success = result.is_ok();
        let receipt = match result {
            Ok(phase) => json!({
                "ok": true,
                "phase": phase,
                "version": CURRENT,
                "arch": ARCH,
                "pid": std::process::id(),
            }),
            Err(error) => json!({
                "ok": false,
                "phase": "failed",
                "version": CURRENT,
                "arch": ARCH,
                "code": error.code,
            }),
        };
        let saved = session.receipt("result.json", receipt).is_ok();
        if !saved {
            eprintln!("HateCut release check could not write its terminal receipt");
        }
        app.exit(i32::from(!success || !saved));
    }
}

async fn accept_a(session: &Session, app: tauri::AppHandle) -> Result<&'static str> {
    let info = updates::update_check().await?;
    session.check_discovery(&info, ARCH)?;
    if session.request.mode == Mode::Discover {
        let dir = session.root.clone();
        let result =
            tauri::async_runtime::spawn_blocking(move || components::release_check_vad(&dir))
                .await
                .map_err(|_| state())?;
        let receipt = match result {
            Ok(info) => info,
            Err(error) => {
                session.receipt("component.json", json!({"ok": false, "code": error.code}))?;
                return Err(error);
            }
        };
        session.receipt("component.json", receipt)?;
        return Ok("discovery");
    }

    let version = session.request.to.clone();
    updates::update_download(app.clone(), version.clone(), Channel::new(|_| Ok(()))).await?;
    session.remember_project(ARCH)?;
    // The production command installs and restarts; success never returns to A.
    updates::update_install(app, version).await?;
    Err(state())
}
