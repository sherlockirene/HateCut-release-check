//! A development-only, single-window guided preview. The only mutating IPC
//! recipe is Open (a fresh local fixture) → Start → Seek → Pause.
mod fixture;
mod socket;

use crate::live::{Error, Result};
use fixture::Fixture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{Manager, WebviewWindow, ipc::Channel};

const SEEK_US: u64 = 32_000_000;
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Failure {
    Offline,
    Busy,
    Invalid,
    Stale,
    Timeout,
    Setup,
    Models,
    Interrupted,
}
type Outcome = std::result::Result<String, Failure>;

impl From<Failure> for Error {
    fn from(value: Failure) -> Self {
        let (code, message) = match value {
            Failure::Offline => (
                "LIVE_OFFLINE",
                "未连接当前目录的开发窗口，请等待开发版启动后再试。",
            ),
            Failure::Busy => (
                "LIVE_BUSY",
                "请手动返回开发版首页并关闭弹窗，再运行演示。没有替换当前项目。",
            ),
            Failure::Invalid => ("LIVE_INVALID", "演示协议不匹配，请使用同一目录的开发版。"),
            Failure::Stale => ("LIVE_STALE", "开发窗口或临时项目已变化，已停止演示。"),
            Failure::Timeout => (
                "LIVE_TIMEOUT",
                "未能及时确认窗口状态。请检查临时项目中的语音任务。",
            ),
            Failure::Setup => ("LIVE_SETUP", "未能准备临时项目，请检查磁盘空间和媒体工具。"),
            Failure::Models => ("LIVE_MODELS", "语音处理未能启动，请检查模型与组件。"),
            Failure::Interrupted => ("LIVE_INTERRUPTED", "检测到手动操作，已停止演示。"),
        };
        Error::new(code, message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Ping,
    Check,
    Open,
    Start,
    Seek,
    Pause,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Instruction {
    ticket: String,
    action: Action,
    expires_at: u64,
    path: Option<PathBuf>,
    revision: Option<u64>,
    position_us: Option<u64>,
}

type Status = std::result::Result<(), Failure>;
type SendStep = Arc<dyn Fn(Instruction) -> bool + Send + Sync>;

#[derive(Default)]
struct Panel {
    session: String,
    grant: Option<(String, std::time::Instant)>,
    send: Option<SendStep>,
    pending: Option<(String, mpsc::Sender<Status>)>,
    // Retain exactly one TempDir while the user can inspect the paused demo.
    project: Option<Arc<Fixture>>,
    open_ticket: Option<String>,
}
static PANEL: LazyLock<Mutex<Panel>> = LazyLock::new(Default::default);

fn ticket() -> String {
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    format!(
        "{}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )
}

impl Panel {
    fn attach(&mut self, send: SendStep) {
        self.session = ticket();
        self.grant = None;
        self.send = Some(send);
        self.pending = None; // wake a waiter if the WebView just reloaded
    }

    fn answer(&mut self, ticket: &str, status: Status) -> bool {
        if self.pending.as_ref().is_none_or(|(id, _)| id != ticket) {
            return false;
        }
        self.pending.take().unwrap().1.send(status).is_ok()
    }
}

fn ask(panel: &Mutex<Panel>, session: &str, action: Action, fixture: Option<&Fixture>) -> Status {
    if fixture.is_some_and(|f| !f.valid()) {
        return Err(Failure::Stale);
    }
    let timeout = if action == Action::Ping {
        Duration::from_millis(1400)
    } else {
        TIMEOUT
    };
    let (tx, rx) = mpsc::channel();
    let id = ticket();
    let send = {
        let mut panel = panel.lock().unwrap();
        if panel.session != session {
            return Err(Failure::Stale);
        }
        let send = panel.send.clone().ok_or(Failure::Offline)?;
        if action == Action::Open {
            panel.open_ticket = Some(id.clone());
        }
        panel.pending = Some((id.clone(), tx));
        send
    };
    let sent = send(Instruction {
        ticket: id.clone(),
        action,
        expires_at: (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            + timeout)
            .as_millis() as u64,
        path: fixture.map(|p| p.path.clone()),
        revision: fixture.map(|p| p.revision),
        position_us: (action == Action::Seek).then_some(SEEK_US),
    });
    if sent {
        match rx.recv_timeout(timeout) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Failure::Stale),
            _ => {}
        }
    }
    panel.lock().unwrap().answer(&id, Err(Failure::Timeout));
    Err(if sent {
        Failure::Timeout
    } else {
        Failure::Stale
    })
}

fn receive(panel: &Mutex<Panel>, session: Option<String>) -> Outcome {
    if let Some(grant) = session {
        let session = {
            let mut panel = panel.lock().unwrap();
            let Some((expected, issued)) = panel.grant.take() else {
                return Err(Failure::Stale);
            };
            if grant != expected || issued.elapsed() > Duration::from_secs(4) {
                return Err(Failure::Stale);
            }
            panel.session.clone()
        };
        handle(panel, Some(session))?;
        return Ok(grant);
    }
    let current = handle(panel, None)?;
    // A Channel may outlive the old page during hot reload. Only a fresh
    // round-trip through the mounted React root indicates readiness.
    ask(panel, &current, Action::Ping, None).map_err(|_| Failure::Offline)?;
    let mut panel = panel.lock().unwrap();
    if panel.session != current {
        return Err(Failure::Offline);
    }
    let grant = ticket();
    panel.grant = Some((grant.clone(), std::time::Instant::now()));
    Ok(grant)
}

fn handle(panel: &Mutex<Panel>, session: Option<String>) -> Outcome {
    let Some(session) = session else {
        let panel = panel.lock().unwrap();
        return panel
            .send
            .as_ref()
            .map(|_| panel.session.clone())
            .ok_or(Failure::Offline);
    };
    ask(panel, &session, Action::Check, None)?;
    let demo = Arc::new(Fixture::create().ok_or(Failure::Setup)?);
    {
        let mut panel = panel.lock().unwrap();
        if panel.session != session {
            return Err(Failure::Stale);
        }
        panel.open_ticket = None;
        panel.project = Some(demo.clone());
    }
    for action in [Action::Open, Action::Start, Action::Seek, Action::Pause] {
        if let Err(error) = ask(panel, &session, action, Some(&demo)) {
            // Never keep an unattended demo transcribing on reload/timeout.
            if error != Failure::Interrupted && demo.valid() {
                let _ =
                    crate::live::Store::open(&demo.path).and_then(|s| s.speech_pause("asset-1", 0));
            }
            return Err(error);
        }
    }
    Ok(session)
}

fn permitted(window: &WebviewWindow) -> bool {
    tauri::is_dev()
        && window.label() == "main"
        && window.app_handle().webview_windows().len() == 1
        && window.url().ok().is_some_and(|url| {
            window
                .app_handle()
                .config()
                .build
                .dev_url
                .as_ref()
                .is_some_and(|base| base.origin() == url.origin())
        })
}

#[tauri::command]
pub(crate) fn demo_bind(window: WebviewWindow, version: u8, events: Channel<Instruction>) -> bool {
    if version != 1 || !permitted(&window) {
        return false;
    }
    PANEL.lock().unwrap().attach(Arc::new(move |command| {
        permitted(&window) && events.send(command).is_ok()
    }));
    true
}

#[tauri::command]
pub(crate) fn demo_reply(window: WebviewWindow, ticket: String, failure: Option<Failure>) -> bool {
    permitted(&window)
        && PANEL
            .lock()
            .unwrap()
            .answer(&ticket, failure.map_or(Ok(()), Err))
}

#[tauri::command]
pub(crate) fn demo_release(window: WebviewWindow, ticket: String) {
    if !permitted(&window) {
        return;
    }
    let mut panel = PANEL.lock().unwrap();
    if panel.open_ticket.as_ref() == Some(&ticket) {
        panel.open_ticket = None;
        let demo = panel.project.take();
        drop(panel);
        drop(demo);
    }
}

pub(crate) fn release() {
    let project = PANEL.lock().unwrap().project.take();
    drop(project);
}

pub(crate) fn install() {
    if !tauri::is_dev() {
        return;
    }
    let Ok(server) = socket::Server::bind() else {
        return;
    };
    std::thread::spawn(move || {
        // Retain the lease until the listener exits. Requests are serial and
        // bounded; there is no detached task queue that could replay a preview.
        let server = server;
        for stream in server.listener.incoming().flatten() {
            let _ = socket::serve(stream, |session| receive(&PANEL, session));
        }
    });
}

pub fn command(operation: &str) -> Result<Value> {
    if !tauri::is_dev() || !matches!(operation, "status" | "preview") {
        return Err(Failure::Invalid.into());
    }
    let session = socket::call(None)?;
    if operation == "status" {
        return Ok(json!({"ready":true}));
    }
    if socket::call(Some(session.clone()))? != session {
        return Err(Failure::Stale.into());
    }
    Ok(json!({"opened":true, "speechStarted":true, "positionUs":SEEK_US, "paused":true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_requires_heartbeat_even_with_a_registered_renderer() {
        let panel = Mutex::new(Panel::default());
        panel.lock().unwrap().attach(Arc::new(|step| {
            assert_eq!(step.action, Action::Ping);
            false
        }));
        assert_eq!(receive(&panel, None), Err(Failure::Offline));
    }

    #[test]
    fn heartbeat_is_single_use_and_consumed_even_if_the_home_view_is_busy() {
        let panel = Arc::new(Mutex::new(Panel::default()));
        let weak = Arc::downgrade(&panel);
        panel.lock().unwrap().attach(Arc::new(move |step| {
            let result = if step.action == Action::Ping {
                Ok(())
            } else {
                Err(Failure::Busy)
            };
            weak.upgrade()
                .unwrap()
                .lock()
                .unwrap()
                .answer(&step.ticket, result)
        }));
        let token = receive(&panel, None).unwrap();
        assert_eq!(receive(&panel, Some(token.clone())), Err(Failure::Busy));
        assert_eq!(receive(&panel, Some(token)), Err(Failure::Stale));
        let newer = receive(&panel, None).unwrap();
        panel
            .lock()
            .unwrap()
            .attach(Arc::new(|_| panic!("stale client")));
        assert_eq!(receive(&panel, Some(newer)), Err(Failure::Stale));
    }

    #[test]
    fn reload_disconnects_waiter_rejects_old_receipts_and_never_replays() {
        let panel = Arc::new(Mutex::new(Panel::default()));
        let (tx, rx) = mpsc::channel();
        panel
            .lock()
            .unwrap()
            .attach(Arc::new(move |step| tx.send(step).is_ok()));
        let old = handle(&panel, None).unwrap();
        let other = panel.clone();
        let session = old.clone();
        let waiter = std::thread::spawn(move || handle(&other, Some(session)));
        let first = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(first.action, Action::Check);
        let mut view = panel.lock().unwrap();
        assert!(!view.answer("unknown", Ok(())));
        view.attach(Arc::new(|_| panic!("stale request")));
        assert!(!view.answer(&first.ticket, Ok(())));
        drop(view);
        assert_eq!(waiter.join().unwrap(), Err(Failure::Stale));
        assert_eq!(handle(&panel, Some(old)), Err(Failure::Stale));
        assert!(panel.lock().unwrap().project.is_none());
    }

    #[test]
    fn busy_home_does_not_create_or_touch_a_project() {
        let panel = Arc::new(Mutex::new(Panel::default()));
        let weak = Arc::downgrade(&panel);
        panel.lock().unwrap().attach(Arc::new(move |step| {
            assert_eq!(step.action, Action::Check);
            weak.upgrade()
                .unwrap()
                .lock()
                .unwrap()
                .answer(&step.ticket, Err(Failure::Busy))
        }));
        let session = handle(&panel, None).unwrap();
        assert_eq!(handle(&panel, Some(session)), Err(Failure::Busy));
        assert!(panel.lock().unwrap().project.is_none());
    }

    #[test]
    fn synthetic_fixture_only_and_real_store_pause_resume_and_revision() {
        let panel = Arc::new(Mutex::new(Panel::default()));
        let weak = Arc::downgrade(&panel);
        let actions = Arc::new(Mutex::new(Vec::new()));
        let saved = actions.clone();
        panel.lock().unwrap().attach(Arc::new(move |step| {
            saved.lock().unwrap().push(step.action);
            if let Some(path) = &step.path {
                let store = crate::live::Store::open(path).unwrap();
                assert_eq!(
                    Some(store.snapshot().unwrap().audio_revision()),
                    step.revision
                );
                let status = || serde_json::to_value(store.speech_status().unwrap()).unwrap();
                match step.action {
                    Action::Open => {
                        assert_eq!(status()[0]["paused"], true);
                        assert!(status()[0]["queued"].as_u64().unwrap() > 0);
                    }
                    Action::Start => {
                        store.speech_resume("asset-1", 0).unwrap();
                        assert_eq!(status()[0]["paused"], false);
                    }
                    Action::Seek => assert_eq!(step.position_us, Some(32_000_000)),
                    Action::Pause => {
                        store.speech_pause("asset-1", 0).unwrap();
                        assert_eq!(status()[0]["paused"], true);
                    }
                    Action::Ping | Action::Check => panic!("check cannot contain a file"),
                }
            }
            weak.upgrade()
                .unwrap()
                .lock()
                .unwrap()
                .answer(&step.ticket, Ok(()))
        }));
        let session = handle(&panel, None).unwrap();
        handle(&panel, Some(session)).unwrap();
        assert_eq!(
            *actions.lock().unwrap(),
            [
                Action::Check,
                Action::Open,
                Action::Start,
                Action::Seek,
                Action::Pause
            ]
        );
        let demo = panel.lock().unwrap().project.take().unwrap();
        let path = demo.path.clone();
        let store = crate::live::Store::open(&path).unwrap();
        store
            .timeline_compose(store.snapshot().unwrap().revision, vec![])
            .unwrap();
        assert!(!demo.valid());
        drop(demo);
        assert!(!path.exists());
    }
}
