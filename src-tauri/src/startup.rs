//! One launch, fixed slots, no disk/logging, no application data. The web
//! sample arrives only after the first paint opportunity or on user request.
use std::{
    fmt::Write,
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
#[cfg(feature = "startup-diagnostics")]
use std::{
    thread::{self, Thread},
    time::Duration,
};
use tauri_plugin_clipboard_manager::ClipboardExt;

#[cfg(all(target_os = "macos", feature = "startup-diagnostics"))]
pub(crate) mod order;
#[cfg(all(target_os = "macos", feature = "startup-diagnostics"))]
mod wk;

#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "startup-diagnostics"), allow(dead_code))]
pub(crate) enum Step {
    Built,
    Window,
    WebView,
    Setup,
    Configured,
    Ready,
    Policy,
    Scheme,
    Dispatch,
    HtmlStart,
    HtmlReady,
    Handoff,
    Returned,
    Navigation,
    Loaded,
    Scheduled,
    DeferredCreate,
    DeferredReturn,
}
const NATIVE: [&str; 18] = [
    "Tauri 初始化返回",
    "窗口就绪回调",
    "WebView 就绪回调",
    "开始设置",
    "完成设置",
    "事件循环就绪",
    "首页导航决策回调",
    "WK 发来首页协议请求",
    "首页请求分派给 Tauri",
    "内置首页 HTML 查询开始",
    "内置首页 HTML 读取返回",
    "首页响应交给 WK 回调入口",
    "首页响应回调返回",
    "WebView 提交导航",
    "页面加载结束",
    "B · Ready 尾部登记",
    "B · 后续事件开始建窗",
    "B · 建窗调用返回",
];
const WEB: [&str; 12] = [
    "导航起点",
    "收到 HTML 响应",
    "页面初始化脚本",
    "JS 模块入口（依赖已加载）",
    "首页 DOM 提交",
    "首页首个可见帧机会",
    "首页交互就绪探针",
    "首次内容绘制 FCP",
    "最近列表数据返回",
    "缓存大小读取完成",
    "首页首次可信输入",
    "JS 模块开始执行",
];
#[derive(Default)]
struct Record {
    marks: [Option<f64>; NATIVE.len()],
    navigations: u32,
    #[cfg(feature = "startup-diagnostics")]
    pulses: [Option<(f64, Option<f64>)>; TICKS.len()],
    #[cfg(all(target_os = "macos", feature = "startup-diagnostics"))]
    request: wk::Request,
    #[cfg(all(target_os = "macos", feature = "startup-diagnostics"))]
    mode: order::Mode,
    #[cfg(target_os = "macos")]
    project_requested: Option<f64>,
}
impl Record {
    fn mark(&mut self, step: Step, ms: f64) {
        if !ms.is_finite() || ms < 0. {
            return;
        }
        if self.navigations > 0
            && matches!(
                step,
                Step::Policy
                    | Step::Scheme
                    | Step::Dispatch
                    | Step::HtmlStart
                    | Step::HtmlReady
                    | Step::Handoff
            )
        {
            return;
        }
        if matches!(step, Step::Navigation) {
            self.navigations = self.navigations.saturating_add(1);
        }
        if matches!(step, Step::Loaded) && self.navigations > 1 {
            return;
        }
        self.marks[step as usize].get_or_insert(ms);
    }
    #[cfg(feature = "startup-diagnostics")]
    fn sent(&mut self, index: usize, ms: f64) -> bool {
        if self.navigations > 0
            || self.pulses[index].is_some()
            || self.pulses.iter().flatten().any(|(_, end)| end.is_none())
        {
            return false;
        }
        self.pulses[index] = Some((ms, None));
        true
    }

    #[cfg(feature = "startup-diagnostics")]
    fn answered(&mut self, index: usize, ms: f64) {
        if let Some((start, end)) = &mut self.pulses[index] {
            if ms >= *start {
                end.get_or_insert(ms);
            }
        }
    }

    fn gaps(&self, out: &mut String) {
        #[cfg(target_os = "macos")]
        use Step::*;
        #[cfg(target_os = "macos")]
        let interval = |out: &mut String, from: Step, to: Step, label: &str| {
            let duration = self.marks[from as usize]
                .zip(self.marks[to as usize])
                .and_then(|(a, b)| (b >= a).then_some(b - a));
            line(out, label, duration);
        };
        #[cfg(target_os = "macos")]
        {
            out.push_str("\n区间耗时（同一原生时钟，缺端点或逆序不推算）");
            interval(out, WebView, Navigation, "就绪→提交（总区间）");
            interval(out, WebView, Policy, "就绪→导航决策");
        }
        #[cfg(all(feature = "startup-diagnostics", target_os = "macos"))]
        {
            if self.marks[Scheduled as usize].is_some() {
                interval(out, Scheduled, DeferredCreate, "B · 登记→后续事件等待");
                interval(out, DeferredCreate, DeferredReturn, "B · 建窗调用耗时");
            }
            out.push_str("\nWebView 就绪是初始 loadRequest 已调用的时间上界；临时导航开始（didStartProvisionalNavigation）未取得。");
            for (from, to, label) in [
                (Policy, Scheme, "决策→首页协议请求"),
                (Scheme, Dispatch, "请求→分派"),
                (Dispatch, HtmlStart, "分派→查询"),
                (HtmlStart, HtmlReady, "查询内置 HTML"),
                (HtmlReady, Handoff, "读取返回→交回响应"),
                (Handoff, Navigation, "交回响应→提交"),
            ] {
                interval(out, from, to, label);
            }
            out.push_str(
                "\n响应计时指调用 WK 的边界，不证明接收成功或上屏；开发服务器不走内置首页协议。",
            );
        }
        #[cfg(feature = "startup-diagnostics")]
        self.pulse_report(out);
    }

    #[cfg(feature = "startup-diagnostics")]
    fn pulse_report(&self, out: &mut String) {
        out.push_str("\n主线程抽样（后台投递→执行，非持续监控）");
        let mut peak: Option<f64> = None;
        for &(start, end) in self.pulses.iter().flatten() {
            if let Some(end) = end {
                let delay = end - start;
                peak = Some(peak.unwrap_or(0.).max(delay));
                let _ = write!(out, "\n{start:.1}→{end:.1} · 等待 {delay:.1}");
            } else {
                let _ = write!(out, "\n{start:.1}→未取得");
            }
        }
        line(out, "已回执最大等待", peak);
    }

    fn report(&self, sample: Sample) -> String {
        let mut text = format!(
            "{} {} · {} · {} · {}\n启动记录（毫秒） · 不含点击图标到进入程序之前的时间\n原生入口 0.0",
            crate::product_name(),
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            if tauri::is_dev() {
                "开发版"
            } else if cfg!(debug_assertions) {
                "调试构建（内置网页）"
            } else {
                "正式构建"
            }
        );
        #[cfg(all(target_os = "macos", feature = "startup-diagnostics"))]
        {
            let _ = write!(text, "\n启动对照 {}", self.mode.label());
        }
        #[cfg(not(feature = "startup-diagnostics"))]
        text.push_str("\n轻量记录 · 未开启协议追踪和主线程抽样");
        for (index, (name, value)) in NATIVE.iter().zip(self.marks).enumerate() {
            if !cfg!(feature = "startup-diagnostics")
                && (Step::Scheme as usize..=Step::Returned as usize).contains(&index)
            {
                continue;
            }
            if index >= Step::Scheduled as usize && self.marks[Step::Scheduled as usize].is_none() {
                break;
            }
            line(&mut text, name, value);
        }
        self.gaps(&mut text);
        // A webview reload belongs to another navigation. Never identify its
        // first frame with this process's startup.
        let sync = sample.sync.filter(|[a, b, c]| {
            self.navigations <= 1 && *a >= 0. && a <= c && c - a <= 100. && *b >= 0.
        });
        let offset = sync
            .map(|[a, b, c]| b - (a + c) * 0.5)
            .filter(|v| v.is_finite() && *v >= 0.);
        #[cfg(target_os = "macos")]
        {
            let decision = self.marks[Step::Policy as usize];
            line(&mut text, "原生入口→首页导航决策", decision);
            let frame = offset
                .zip(sample.marks[5])
                .filter(|(_, ms)| *ms >= 0.)
                .map(|(origin, ms)| origin + ms)
                .filter(|v| v.is_finite() && decision.is_none_or(|d| *v >= d));
            line(&mut text, "原生入口→首页首个可见帧机会（IPC 估计）", frame);
            if self
                .project_requested
                .is_some_and(|open| frame.is_none_or(|end| open <= end))
            {
                text.push_str("\n首页首帧前或时钟未校准时收到打开项目请求（排除）");
            }
        }
        if let (Some([a, _, c]), Some(_)) = (sync, offset) {
            let _ = write!(
                text,
                "\n网页时间已折算至原生入口（IPC 中点估计，往返 {:.1} ms）",
                c - a
            );
        } else {
            text.push_str("\n已重新加载或时钟未校准：以下单独以当前页面导航为 0，不与原生相减");
        }
        for (name, value) in WEB.iter().zip(sample.marks) {
            line(
                &mut text,
                name,
                value
                    .filter(|v| v.is_finite() && *v >= 0.)
                    .map(|v| v + offset.unwrap_or(0.))
                    .filter(|v| v.is_finite()),
            );
        }
        text.push_str("\n首页帧为可见页面提交后连续两帧的估计；交互探针为其后主线程可执行且新建按钮可用，不是屏幕实显或实际点击。未取得含不支持、尚未发生或初始页面已离开。");
        text
    }
}
fn line(out: &mut String, name: &str, value: Option<f64>) {
    if let Some(ms) = value {
        let _ = write!(out, "\n{name} {ms:.1}");
    } else {
        let _ = write!(out, "\n{name} 未取得");
    }
}
static START: OnceLock<Instant> = OnceLock::new();
static RECORD: LazyLock<Arc<Mutex<Record>>> = LazyLock::new(Default::default);
static COMMITTED: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "startup-diagnostics")]
static WATCHER: OnceLock<Thread> = OnceLock::new();
#[cfg(feature = "startup-diagnostics")]
const TICKS: [u64; 8] = [0, 125, 500, 1500, 3000, 6000, 9000, 12000];

// The runtime dispatches inline when called on the main thread. Only post
// from the observer, never wait in setup/IPC; at most one callback pending.
#[cfg(feature = "startup-diagnostics")]
pub(crate) fn observe(app: tauri::AppHandle) {
    if COMMITTED.load(Ordering::Relaxed) {
        return;
    }
    let start = Instant::now();
    let _ = thread::Builder::new()
        .name("startup-pulses".into())
        .spawn(move || {
            if WATCHER.set(thread::current()).is_err() {
                return;
            }
            for (index, offset) in TICKS.into_iter().enumerate() {
                let due = start + Duration::from_millis(offset);
                while !COMMITTED.load(Ordering::Acquire) && Instant::now() < due {
                    thread::park_timeout(due.saturating_duration_since(Instant::now()));
                }
                if COMMITTED.load(Ordering::Acquire) {
                    break;
                }
                if !RECORD
                    .lock()
                    .is_ok_and(|mut r| r.sent(index, startup_clock()))
                {
                    continue;
                }
                if app
                    .run_on_main_thread(move || {
                        let now = startup_clock();
                        if let Ok(mut r) = RECORD.lock() {
                            r.answered(index, now);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
}

pub(crate) fn navigation(main: bool, url: &tauri::Url) -> bool {
    if main
        && !COMMITTED.load(Ordering::Acquire)
        && matches!(url.path(), "" | "/" | "/index.html")
        && url.host_str() == Some("localhost")
        && (url.scheme() == "tauri"
            || (tauri::is_dev() && url.scheme() == "http" && url.port() == Some(1420)))
    {
        mark(Step::Policy);
    }
    true // Observe only. Never change navigation policy.
}

pub(crate) fn instrument(context: tauri::Context<tauri::Wry>) -> tauri::Context<tauri::Wry> {
    #[cfg(all(target_os = "macos", feature = "startup-diagnostics"))]
    if !tauri::is_dev() {
        return wk::instrument(context);
    }
    context
}
#[cfg(target_os = "macos")]
pub(crate) fn project_requested() {
    let now = startup_clock();
    if let Ok(mut r) = RECORD.lock() {
        r.project_requested.get_or_insert(now);
    }
}

pub(crate) fn begin() {
    START.get_or_init(Instant::now);
}
pub(crate) fn mark(step: Step) {
    let now = startup_clock();
    if matches!(step, Step::Navigation) {
        COMMITTED.store(true, Ordering::Release);
        #[cfg(feature = "startup-diagnostics")]
        if let Some(watcher) = WATCHER.get() {
            watcher.unpark();
        }
    }
    if let Ok(mut record) = RECORD.lock() {
        record.mark(step, now);
    }
}
#[tauri::command]
pub(crate) fn startup_clock() -> f64 {
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
}
// One fixed receipt for a CI-launched package. No project state, network,
// file access, or output on ordinary builds.
#[cfg(feature = "intel-artifact-preview")]
#[tauri::command]
pub(crate) async fn intel_artifact_home_ready(app: tauri::AppHandle) {
    #[cfg(hatecut_release_check)]
    {
        use tauri::Manager;
        app.state::<crate::release_check::Probe>()
            .home(app.clone())
            .await;
    }
    #[cfg(not(hatecut_release_check))]
    let _ = app;
    if std::env::var("HATECUT_INTEL_HOME_SMOKE").as_deref() == Ok("1") {
        println!("HATECUT_INTEL_ARTIFACT_HOME_READY");
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct Sample {
    marks: [Option<f64>; 12],
    sync: Option<[f64; 3]>,
}
#[tauri::command]
pub(crate) fn copy_startup(app: tauri::AppHandle, sample: Sample) -> Result<(), ()> {
    let text = RECORD.lock().map_err(|_| ())?.report(sample);
    app.clipboard().write_text(text).map_err(|_| ())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Sample {
        let mut marks = [None; 12];
        marks[0] = Some(0.);
        marks[4] = Some(400.);
        Sample {
            marks,
            sync: Some([700., 1002., 704.]),
        }
    }
    #[test]
    fn report_identifies_current_product() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let text = Record::default().report(sample());
        assert!(text.starts_with(&format!("{} ", config["productName"].as_str().unwrap())));
    }

    #[test]
    fn policy_observes_only_home_and_always_delegates() {
        for (main, url) in [
            (false, "tauri://localhost/"),
            (true, "tauri://localhost/other"),
            (true, "https://invalid.example/"),
        ] {
            assert!(navigation(main, &tauri::Url::parse(url).unwrap()));
            assert!(RECORD.lock().unwrap().marks[Step::Policy as usize].is_none());
        }
        assert!(navigation(
            true,
            &tauri::Url::parse("tauri://localhost/").unwrap()
        ));
        assert!(RECORD.lock().unwrap().marks[Step::Policy as usize].is_some());
    }

    #[test]
    fn pre_commit_slots_cannot_be_filled_by_a_reload() {
        let mut r = Record::default();
        r.mark(Step::WebView, 130.);
        r.mark(Step::Policy, f64::NAN);
        r.mark(Step::Policy, -1.);
        r.mark(Step::Navigation, 10239.);
        r.mark(Step::Policy, 11000.);
        r.mark(Step::HtmlStart, 12000.);
        r.mark(Step::Handoff, 12300.);
        let text = r.report(sample());
        assert!(text.contains("首页导航决策回调 未取得"));
        #[cfg(not(feature = "startup-diagnostics"))]
        {
            assert!(text.contains("轻量记录"));
            assert!(!text.contains("WK 发来"));
            assert!(!text.contains("B ·"));
            assert!(!text.contains("已回执最大等待"));
        }
        #[cfg(feature = "startup-diagnostics")]
        assert!(text.contains("内置首页 HTML 查询开始 未取得"));
        #[cfg(feature = "startup-diagnostics")]
        assert!(text.contains("首页响应交给 WK 回调入口 未取得"));
        #[cfg(target_os = "macos")]
        assert!(text.contains("就绪→提交（总区间） 10109.0"));
    }

    #[cfg(all(target_os = "macos", feature = "startup-diagnostics"))]
    #[test]
    fn waiting_before_html_is_not_asset_io_or_navigation_commit() {
        for (request, ready, reply, expected) in [
            (10150., 10154., 10155., "决策→首页协议请求 10000.0"),
            (150., 10154., 10155., "查询内置 HTML 10002.0"),
            (150., 154., 10155., "读取返回→交回响应 10001.0"),
            (150., 154., 155., "交回响应→提交 10005.0"),
        ] {
            use Step::*;
            let mut r = Record::default();
            for (step, time) in [
                (WebView, 131.),
                (Policy, 150.),
                (Scheme, request),
                (Dispatch, request + 1.),
                (HtmlStart, request + 2.),
                (HtmlReady, ready),
                (Handoff, reply),
                (Returned, reply + 0.5),
                (Navigation, 10160.),
            ] {
                r.mark(step, time);
            }
            let text = r.report(sample());
            assert!(text.contains(expected), "{text}");
            assert!(text.contains("didStartProvisionalNavigation）未取得"));
            assert!(text.contains("就绪→提交（总区间） 10029.0"));
        }
    }

    #[cfg(feature = "startup-diagnostics")]
    #[test]
    fn main_queue_probe_is_bounded_and_reports_only_real_acks() {
        let mut r = Record::default();
        assert!(r.sent(0, 131.));
        for n in 1..TICKS.len() - 1 {
            assert!(!r.sent(n, 250.));
        }
        r.answered(0, 125.);
        let text = r.report(sample());
        assert!(text.contains("131.0→未取得"));
        assert!(text.contains("已回执最大等待 未取得"));
        r.answered(0, 10131.);
        r.answered(0, 12000.);
        assert!(r.sent(TICKS.len() - 1, 12131.));
        r.mark(Step::Navigation, 12131.5);
        r.answered(TICKS.len() - 1, 12132.);
        assert!(!r.sent(2, 12135.));
        let text = r.report(sample());
        assert!(text.contains("已回执最大等待 10000.0"));
        assert!(text.contains("12131.0→12132.0 · 等待 1.0"));
    }

    #[test]
    fn fixed_launch_offsets_and_reload_do_not_mix() {
        let mut record = Record::default();
        record.mark(Step::Navigation, 210.);
        record.mark(Step::Window, 150.);
        record.mark(Step::Window, 1000.);
        let text = record.report(sample());
        assert!(text.contains("窗口就绪回调 150.0"));
        assert!(text.contains("首页 DOM 提交 700.0"));
        assert!(text.contains("首次内容绘制 FCP 未取得"));
        record.mark(Step::Navigation, 8000.);
        record.mark(Step::Loaded, 8100.);
        let text = record.report(sample());
        assert!(text.contains("首页 DOM 提交 400.0"));
        assert!(text.contains("WebView 提交导航 210.0"));
        assert!(text.contains("页面加载结束 未取得"));
        assert!(text.contains("不与原生相减"));
    }
}
