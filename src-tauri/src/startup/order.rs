//! Single-process macOS diagnostic. No URL override, prewarming, timer,
//! user preference, extra window or dispatch to a second instance.
use super::{RECORD, Step, mark};
use std::{ffi::OsString, path::Path};
use tauri::{
    AppHandle, Manager, RunEvent, Runtime, WebviewWindowBuilder,
    utils::config::{WebviewUrl, WindowConfig},
};

const FLAG: &str = "--podcast-startup-after-ready";

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Normal,
    Deferred,
    Skipped,
    Existing,
    Failed,
}

impl Mode {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Normal => "A · 默认自动建窗",
            Self::Deferred => "B · Ready 返回后在 MainEventsCleared 建窗",
            Self::Skipped => "B 未启用 · 参数或配置不符，按原方式启动（排除）",
            Self::Existing => "B 未执行 · 已有主窗口（排除）",
            Self::Failed => "B 建窗失败（排除）",
        }
    }
}

#[derive(Default)]
pub(crate) struct Plan {
    // Take before invoking the framework. Re-entry or further event-loop
    // notifications must never create another window, even on failure.
    pending: Option<Box<WindowConfig>>,
    ready: bool,
}

fn mode(value: Mode) {
    if let Ok(mut r) = RECORD.lock() {
        r.mode = value;
    }
}

impl Plan {
    pub(crate) fn prepare(context: &mut tauri::Context<tauri::Wry>) -> Self {
        let (requested, plan) = Self::select(
            !tauri::is_dev(),
            std::env::args_os().skip(1),
            &mut context.config_mut().app.windows,
        );
        if requested != Mode::Normal {
            mode(requested);
        }
        plan
    }

    fn select(
        bundled: bool,
        mut args: impl Iterator<Item = OsString>,
        windows: &mut [WindowConfig],
    ) -> (Mode, Self) {
        let skipped = (Mode::Skipped, Self::default());
        if args.next().as_deref() != Some(FLAG.as_ref()) {
            return if args.any(|a| a == FLAG) {
                skipped
            } else {
                (Mode::Normal, Self::default())
            };
        }
        let [main] = windows else {
            return skipped;
        };
        if !bundled
            || args.next().is_some()
            || !main.create
            || main.label != "main"
            || !matches!(&main.url, WebviewUrl::App(path) if path == Path::new("index.html"))
        {
            return skipped;
        }
        let pending = Some(Box::new(main.clone()));
        // Tauri setup filters this one bit. Pass the *original* configuration
        // to the exact same builder that normal setup uses.
        main.create = false;
        (
            Mode::Deferred,
            Self {
                pending,
                ready: false,
            },
        )
    }

    fn due(&mut self, event: &RunEvent) -> Option<Box<WindowConfig>> {
        if self.pending.is_none() {
            return None;
        }
        match event {
            RunEvent::Ready if !self.ready => {
                self.ready = true;
                mark(Step::Scheduled);
                None
            }
            // On macOS Tao 0.38 dispatches this from a run-loop observer,
            // never inside Ready. A main-thread task could run inline instead.
            RunEvent::MainEventsCleared if self.ready => self.pending.take(),
            RunEvent::Exit => {
                self.pending = None;
                None
            }
            _ => None,
        }
    }

    fn create<R: Runtime>(app: &AppHandle<R>, original: &WindowConfig) -> Mode {
        if app.get_webview_window(&original.label).is_some() {
            return Mode::Existing;
        }
        match WebviewWindowBuilder::from_config(app, original).and_then(|builder| builder.build()) {
            Ok(_) => Mode::Deferred,
            Err(_) => Mode::Failed,
        }
    }

    pub(crate) fn event<R: Runtime>(&mut self, app: &AppHandle<R>, event: &RunEvent) {
        let Some(original) = self.due(event) else {
            return;
        };
        mark(Step::DeferredCreate);
        let result = Self::create(app, &original);
        mark(Step::DeferredReturn);
        mode(result);
        if result == Mode::Failed && app.webview_windows().is_empty() {
            // This instance has no usable window. Do not retry a possibly
            // half-created WebView, persist a flag, or hide the failed trial.
            use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
            let handle = app.clone();
            app.dialog().message("启动对照 B 未能创建主窗口。这次不纳入比较。请正常重新启动软件，如需打开项目，请重新选择。")
                .kind(MessageDialogKind::Error)
                .show(move |_| { if handle.webview_windows().is_empty() {handle.exit(1);} });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Record, Sample};
    use super::*;
    use crate::desktop::project_commands::{PendingProject, open_event, project_take_open};
    use tauri::test::{mock_builder, mock_context, noop_assets};

    // Load the checked-in window config including Tauri defaults, not a
    // specially constructed "test" window with different security or origin.
    fn home() -> WindowConfig {
        let json: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(json["app"]["windows"].as_array().unwrap().len(), 1);
        serde_json::from_value(json["app"]["windows"][0].clone()).unwrap()
    }

    #[test]
    fn default_launch_inputs_and_unrecognized_configs_are_never_rewritten() {
        for (bundled, args, mode) in [
            (true, vec![], Mode::Normal),
            (true, vec!["test.podedit"], Mode::Normal),
            (true, vec![FLAG, "test.podedit"], Mode::Skipped),
            (true, vec!["test.podedit", FLAG], Mode::Skipped),
            (true, vec![FLAG, FLAG], Mode::Skipped),
            (false, vec![FLAG], Mode::Skipped),
        ] {
            let mut configs = [home()];
            let (choice, p) =
                Plan::select(bundled, args.into_iter().map(OsString::from), &mut configs);
            assert_eq!(mode, choice);
            assert!(p.pending.is_none());
            assert_eq!(configs, [home()]);
        }
        let mut external = home();
        external.url = WebviewUrl::External("https://invalid.example/".parse().unwrap());
        let mut off = home();
        off.create = false;
        for mut configs in [vec![], vec![external], vec![off], vec![home(), home()]] {
            let before = configs.clone();
            assert_eq!(
                Plan::select(true, [FLAG.into()].into_iter(), &mut configs).0,
                Mode::Skipped
            );
            assert_eq!(before, configs);
        }
    }

    #[test]
    fn later_turn_once_exit_and_unmodified_builder_input() {
        let mut configs = [home()];
        let (m, mut p) = Plan::select(true, [FLAG.into()].into_iter(), &mut configs);
        assert_eq!(m, Mode::Deferred);
        assert!(!configs[0].create);
        configs[0].create = true;
        assert_eq!(configs[0], home());
        for e in [
            RunEvent::MainEventsCleared,
            RunEvent::Ready,
            RunEvent::Ready,
            RunEvent::Resumed,
        ] {
            assert!(p.due(&e).is_none());
        }
        assert_eq!(*p.due(&RunEvent::MainEventsCleared).unwrap(), home());
        assert!(p.due(&RunEvent::MainEventsCleared).is_none());
        let (_, mut other) = Plan::select(true, [FLAG.into()].into_iter(), &mut configs);
        for e in [RunEvent::Ready, RunEvent::Exit, RunEvent::MainEventsCleared] {
            assert!(other.due(&e).is_none());
        }
    }

    #[test]
    fn real_tauri_builder_on_mock_runtime_queues_open_until_window_is_present() {
        // MockRuntime has no WK, app menu, singleton plugin, or real project.
        let mut ctx = mock_context(noop_assets());
        ctx.config_mut().app.windows = vec![home()];
        let (_, mut p) = Plan::select(
            true,
            [FLAG.into()].into_iter(),
            &mut ctx.config_mut().app.windows,
        );
        let app = mock_builder()
            .enable_macos_default_menu(false)
            .manage(PendingProject::default())
            .build(ctx)
            .unwrap();
        let shell = app.handle();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.podedit");
        std::fs::write(&path, []).unwrap();
        p.event(shell, &RunEvent::Ready);
        assert!(app.webview_windows().is_empty());
        open_event(shell, path.clone());
        p.event(shell, &RunEvent::MainEventsCleared);
        p.event(shell, &RunEvent::MainEventsCleared);
        assert_eq!(app.webview_windows().len(), 1);
        assert_eq!(Plan::create(shell, &home()), Mode::Existing);
        assert_eq!(project_take_open(app.state()), Some(path));
        assert_eq!(project_take_open(app.state()), None);
        let mut invalid = home();
        invalid.label = "missing-parent".into();
        invalid.parent = Some("not-present".into());
        assert_eq!(Plan::create(shell, &invalid), Mode::Failed);
        assert_eq!(app.webview_windows().len(), 1);
    }

    #[test]
    fn tauri_mock_setup_and_real_run_callbacks_compare_both_orders() {
        // Real Tauri config filtering / callbacks, but no Cocoa, no WK or
        // user process. Only destroy the synthetic MockRuntime window.
        for deferred in [false, true] {
            let mut ctx = mock_context(noop_assets());
            ctx.config_mut().app.windows = vec![home()];
            let (_, mut plan) = Plan::select(
                true,
                deferred.then(|| OsString::from(FLAG)).into_iter(),
                &mut ctx.config_mut().app.windows,
            );
            let app = mock_builder()
                .enable_macos_default_menu(false)
                .setup(move |app| {
                    assert_eq!(app.get_webview_window("main").is_none(), deferred);
                    Ok(())
                })
                .build(ctx)
                .unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let mut clearing = false;
            app.run_return(move |app, event| {
                plan.event(app, &event);
                match event {
                    RunEvent::Ready => tx.send(app.webview_windows().len()).unwrap(),
                    RunEvent::MainEventsCleared if !clearing => {
                        clearing = true;
                        tx.send(app.webview_windows().len()).unwrap();
                        app.get_webview_window("main").unwrap().destroy().unwrap();
                    }
                    _ => {}
                }
            });
            assert_eq!(
                rx.try_iter().collect::<Vec<_>>(),
                [usize::from(!deferred), 1]
            );
        }
    }

    #[test]
    fn copy_compares_process_totals_not_just_a_later_window() {
        let mut r = Record::default();
        let sample = || {
            let mut marks = [None; 12];
            marks[5] = 144.0.into();
            Sample {
                marks,
                sync: Some([160., 10442., 162.]),
            }
        };
        let a = r.report(sample());
        assert!(a.contains("启动对照 A"));
        assert!(!a.contains("B · Ready 尾部登记"));
        r.mode = Mode::Deferred;
        r.mark(Step::Ready, 120.);
        r.mark(Step::Scheduled, 121.);
        r.mark(Step::DeferredCreate, 10121.);
        r.mark(Step::DeferredReturn, 10221.);
        r.mark(Step::WebView, 10221.);
        r.mark(Step::Policy, 10277.4);
        r.mark(Step::Navigation, 10282.9);
        let b = r.report(sample());
        for label in [
            "启动对照 B",
            "登记→后续事件等待 10000.0",
            "B · 建窗调用耗时 100.0",
            "原生入口→首页导航决策 10277.4",
            "原生入口→首页首个可见帧机会（IPC 估计） 10425.0",
            "就绪→导航决策 56.4",
        ] {
            assert!(b.contains(label), "{b}");
        }
        r.project_requested = Some(12000.);
        assert!(!r.report(sample()).contains("打开项目请求（排除）"));
        r.project_requested = Some(10300.);
        assert!(r.report(sample()).contains("打开项目请求（排除）"));
        r.mark(Step::Navigation, 11200.);
        let invalid = r.report(sample());
        assert!(invalid.contains("打开项目请求（排除）"));
        assert!(invalid.contains("原生入口→首页首个可见帧机会（IPC 估计） 未取得"));
    }
}
