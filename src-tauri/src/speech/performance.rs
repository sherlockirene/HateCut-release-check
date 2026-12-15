//! Opt-in timings from this process. No transcript, model paths or audio in reports.
pub(crate) mod full;
use super::Request;
use serde::Serialize;
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    fmt::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

// Enabling this one command does not grant access to developer files.
pub(crate) fn available() -> bool {
    tauri::is_dev() || cfg!(feature = "speech-perf-preview")
}

const PROJECTS: usize = 8;
const LIMIT: usize = 128;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Backend {
    #[cfg(test)]
    Native,
    WorkerRoute(Arc<str>),
    AudioRoute(Arc<str>),
    Python,
    Configured,
    Audio,
}

impl Backend {
    pub(super) fn from_program(path: &Path) -> Self {
        if matches!(
            path.file_stem().and_then(|s| s.to_str()),
            Some("python" | "python3")
        ) {
            Self::Python
        } else {
            Self::Configured
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::WorkerRoute(label) | Self::AudioRoute(label) => label,
            #[cfg(test)]
            Self::Native => "原生 ONNX",
            Self::Python => "Python",
            Self::Configured => "自定义程序",
            Self::Audio => "本机 PCM",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Transcribe,
    Align,
    Vad,
    Punctuate,
    Audio,
}

impl Stage {
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Transcribe => ("转写", "transcribe"),
            Self::Align => ("字级对齐", "align"),
            Self::Vad => ("语音检测", "vad"),
            Self::Punctuate => ("补标点", "punctuate"),
            Self::Audio => ("准备 WAV", "speech_audio_proxy"),
        }
    }
}

#[derive(Clone, Copy)]
struct Sample {
    ms: f64,
    first: bool,
    audio_ms: Option<f64>,
}
type Groups = BTreeMap<(Stage, Backend), VecDeque<Sample>>;
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Action {
    Start,
    Stop,
    Read,
    Copy,
    Clear,
}

// A session token lives only in this registry. Each operation captures a weak
// token at its start: stop, clear or a fresh run invalidate outstanding replies.
#[derive(Default)]
struct Trace {
    active: Option<Arc<()>>,
    groups: Groups,
}

#[derive(Default)]
struct History(VecDeque<(PathBuf, Trace)>);
// Updated while holding HISTORY. Most requests never need the project lock.
// This is only a negative fast path; actual subscriptions still use their tokens.
static ANY_CAPTURE: AtomicBool = AtomicBool::new(false);
static HISTORY: Mutex<History> = Mutex::new(History(VecDeque::new()));

impl History {
    fn find(&self, project: &Path) -> Option<&Trace> {
        self.0
            .iter()
            .find(|(p, _)| p == project)
            .map(|(_, trace)| trace)
    }

    fn update(&mut self, project: &Path, action: Action) -> (Groups, bool) {
        match action {
            Action::Start => {
                self.0.retain(|(p, _)| p != project);
                self.0.push_front((
                    project.to_owned(),
                    Trace {
                        active: Some(Arc::new(())),
                        groups: Groups::new(),
                    },
                ));
                self.0.truncate(PROJECTS);
            }
            Action::Clear | Action::Stop => {
                if let Some((_, trace)) = self.0.iter_mut().find(|(p, _)| p == project) {
                    if matches!(action, Action::Stop) {
                        trace.active = None;
                    } else {
                        trace.groups.clear();
                        trace.active = trace.active.take().map(|_| Arc::new(()));
                    }
                }
            }
            Action::Copy | Action::Read => {}
        }
        self.find(project)
            .map(|t| (t.groups.clone(), t.active.is_some()))
            .unwrap_or_default()
    }

    fn add(&mut self, project: &Path, key: (Stage, Backend), sample: Sample) {
        let Some(index) = self.0.iter().position(|(path, _)| path == project) else {
            return;
        };
        let mut entry = self.0.remove(index).unwrap();
        if entry.1.groups.len() >= 64 && !entry.1.groups.contains_key(&key) {
            entry.1.groups.pop_first();
        }
        let samples = entry.1.groups.entry(key).or_default();
        if samples.len() == LIMIT {
            samples.pop_front();
        }
        samples.push_back(sample);
        self.0.push_front(entry);
    }
}

pub(crate) struct Timer(Weak<()>, Instant);
pub(crate) struct Measurement(Weak<()>, Duration);
impl Measurement {
    pub(super) fn ms(&self) -> f64 {
        self.1.as_secs_f64() * 1000.
    }
}
impl Timer {
    pub(crate) fn elapsed(self) -> Measurement {
        Measurement(self.0, self.1.elapsed())
    }
}

pub(crate) fn start() -> Option<Timer> {
    if crate::perf::scope::active() {
        return full::start();
    }
    if !available() || !ANY_CAPTURE.load(Ordering::Acquire) {
        return None;
    }
    // Recheck at *each* request: a warm queue can outlive the editor.
    CURRENT.with_borrow(|ctx| {
        let history = HISTORY.lock().ok()?;
        let token = history.find(&ctx.as_ref()?.project)?.active.as_ref()?;
        Some(Timer(Arc::downgrade(token), Instant::now()))
    })
}

// Queue processing is synchronous on its own thread. Bind only for its lifetime, so
// manual alignment, seam retries and nested queues don't contaminate another project.
struct Current {
    project: PathBuf,
    wav: Option<(PathBuf, f64)>,
    source: Option<Arc<str>>,
}
thread_local! {
    static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
}

pub(crate) struct Scope(Option<Current>);
impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.replace(self.0.take());
    }
}

pub(crate) fn enter(project: &Path) -> Scope {
    Scope(CURRENT.replace(Some(Current {
        project: project.to_owned(),
        wav: None,
        source: None,
    })))
}

pub(crate) fn bind(identity: Option<Arc<str>>) {
    CURRENT.with_borrow_mut(|ctx| {
        if let Some(ctx) = ctx {
            ctx.source = identity;
        }
    })
}

fn record(
    current: &Current,
    key: (Stage, Backend),
    Measurement(token, elapsed): Measurement,
    first: bool,
    audio_ms: Option<f64>,
) {
    if crate::perf::scope::active() {
        return full::add(
            key,
            token,
            Sample {
                ms: elapsed.as_secs_f64() * 1000.,
                first,
                audio_ms,
            },
        );
    }
    if let Ok(mut history) = HISTORY.lock() {
        if !history
            .find(&current.project)
            .and_then(|trace| trace.active.as_ref())
            .is_some_and(|live| token.ptr_eq(&Arc::downgrade(live)))
        {
            return;
        }
        history.add(
            &current.project,
            key,
            Sample {
                ms: elapsed.as_secs_f64() * 1000.,
                first,
                audio_ms,
            },
        );
    }
}

// Prepared proxies can be handed from the detector lane to the ASR lane.
pub(crate) fn handoff(wav: &Path, samples: u64) {
    CURRENT.with_borrow_mut(|ctx| {
        if let Some(ctx) = ctx {
            ctx.wav = Some((wav.to_owned(), samples as f64 / 16.));
        }
    });
}
pub(crate) fn prepared(wav: &Path, samples: usize, elapsed: Measurement) {
    CURRENT.with_borrow_mut(|ctx| {
        let Some(ctx) = ctx else { return };
        let ms = samples as f64 / 16.;
        ctx.wav = Some((wav.to_owned(), ms));
        record(
            ctx,
            (
                Stage::Audio,
                ctx.source
                    .clone()
                    .map(Backend::AudioRoute)
                    .unwrap_or(Backend::Audio),
            ),
            elapsed,
            false,
            Some(ms),
        );
    });
}

pub(super) fn received(request: &Request<'_>, backend: Backend, first: bool, elapsed: Measurement) {
    CURRENT.with_borrow(|ctx| {
        let Some(ctx) = ctx else { return };
        let (stage, wav) = match request {
            Request::Transcribe { audio, .. } => (Stage::Transcribe, Some(*audio)),
            Request::Vad { audio } => (Stage::Vad, Some(*audio)),
            Request::Align { audio, .. } => (Stage::Align, Some(*audio)),
            Request::Punctuate { .. } => (Stage::Punctuate, None),
        };
        let audio_ms = ctx
            .wav
            .as_ref()
            .filter(|(path, _)| Some(path.as_path()) == wav)
            .map(|(_, ms)| *ms);
        record(ctx, (stage, backend), elapsed, first, audio_ms);
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    label: &'static str,
    event: &'static str,
    backend: String,
    count: usize,
    mean_ms: f64,
    p95_ms: f64,
    first_count: usize,
    warm_mean_ms: Option<f64>,
    rtf: Option<f64>,
    total_ms: f64,
    audio_ms: Option<f64>,
}

#[derive(Serialize)]
pub(crate) struct Report {
    collecting: bool,
    limit: usize,
    rows: Vec<Row>,
}

impl Report {
    fn from_groups((groups, collecting): (Groups, bool)) -> Self {
        let mut rows = Vec::new();
        for ((stage, source), samples) in groups {
            let count = samples.len();
            let mut times: Vec<_> = samples.iter().map(|s| s.ms).collect();
            times.sort_unstable_by(f64::total_cmp);
            let total_ms: f64 = times.iter().sum();
            let audio_ms: Option<f64> = samples.iter().map(|s| s.audio_ms).sum();
            let first_count = samples.iter().filter(|s| s.first).count();
            let warm_mean_ms = (stage != Stage::Audio && count > first_count).then(|| {
                samples
                    .iter()
                    .filter(|s| !s.first)
                    .map(|s| s.ms)
                    .sum::<f64>()
                    / (count - first_count) as f64
            });
            let (label, event) = stage.names();
            rows.push(Row {
                label,
                event,
                backend: if matches!(&source, Backend::AudioRoute(_)) {
                    format!("本机 PCM · {}", source.name())
                } else {
                    source.name().to_owned()
                },
                count,
                first_count,
                warm_mean_ms,
                total_ms,
                audio_ms,
                mean_ms: total_ms / count as f64,
                p95_ms: times[(count * 95).div_ceil(100) - 1],
                rtf: audio_ms.filter(|ms| *ms > 0.).map(|ms| total_ms / ms),
            });
        }
        Self {
            collecting,
            limit: LIMIT,
            rows,
        }
    }

    pub(crate) fn text(&self) -> String {
        let mut out = format!(
            "本地语音性能 · {} · 本次桌面进程 / 当前工程 · 每组最近 {} 次成功请求或 WAV 准备\n",
            std::env::consts::ARCH,
            self.limit
        );
        out.push_str("请求耗时含进程通信，首请求可能含模型加载；非纯推理时间。RTF = 总耗时 / 输入音频时长（含上下文及重试）。\n");
        if self.rows.is_empty() {
            out.push_str("暂无样本");
            return out;
        }
        out.push_str("阶段\t事件\t后端\t次数\t均值(ms)\tP95(ms)\t首请求数\t非首均值(ms)\t合计(ms)\t输入(s)\tRTF\n");
        let opt = |v: Option<f64>| v.map_or_else(|| "—".to_owned(), |n| format!("{n:.3}"));
        for r in &self.rows {
            let _ = writeln!(
                out,
                "{}\t{}\t{}\t{}\t{:.1}\t{:.1}\t{}\t{}\t{:.1}\t{}\t{}",
                r.label,
                r.event,
                r.backend,
                r.count,
                r.mean_ms,
                r.p95_ms,
                r.first_count,
                opt(r.warm_mean_ms),
                r.total_ms,
                opt(r.audio_ms.map(|ms| ms / 1000.)),
                opt(r.rtf)
            );
        }
        out
    }
}

pub(crate) fn snapshot(project: &Path, action: Action) -> Report {
    let groups = {
        let mut history = HISTORY.lock().unwrap_or_else(|error| error.into_inner());
        let groups = history.update(project, action);
        ANY_CAPTURE.store(
            history.0.iter().any(|(_, trace)| trace.active.is_some()),
            Ordering::Release,
        );
        groups
    };
    Report::from_groups(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_performance_requires_preopen_opt_in() {
        let path = Path::new("disabled.podedit");
        let _scope = enter(path);
        if let Some(timer) = start() {
            prepared(Path::new("audio.wav"), 16_000, timer.elapsed());
        }
        assert!(snapshot(path, Action::Read).rows.is_empty());
        assert!(!snapshot(path, Action::Read).collecting);
        assert!(start().is_none());
    }

    #[test]
    fn speech_performance_first_sample_and_warm_queue_ignore_late_results() {
        if !available() {
            return;
        }
        let path = Path::new("next-project.podedit");
        let wav = Path::new("test.wav");
        assert!(snapshot(path, Action::Start).collecting);
        let _scope = enter(path);
        prepared(wav, 16_000, start().unwrap().elapsed());
        let late = start().unwrap();
        let stopped = snapshot(path, Action::Stop);
        assert_eq!(stopped.rows[0].event, "speech_audio_proxy");
        assert_eq!(stopped.rows[0].count, 1);
        assert!(!stopped.collecting);
        assert!(start().is_none());
        assert_eq!(snapshot(path, Action::Copy).rows.len(), 1);
        assert!(snapshot(path, Action::Start).rows.is_empty());
        prepared(wav, 16_000, late.elapsed());
        assert!(snapshot(path, Action::Read).rows.is_empty());
        let before_clear = start().unwrap();
        assert!(snapshot(path, Action::Clear).collecting);
        prepared(wav, 16_000, before_clear.elapsed());
        assert!(snapshot(path, Action::Read).rows.is_empty());
        prepared(wav, 16_000, start().unwrap().elapsed());
        assert_eq!(snapshot(path, Action::Stop).rows[0].count, 1);
        assert!(snapshot(path, Action::Clear).rows.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn speech_performance_covers_create_ingest_and_resume_from_first_wav() {
        use crate::{live::Store, project::files::ImportMedia};
        use std::{env, fs, process::Command};
        if !available() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        // Keep the isolated worker override out of other tests. Only replace
        // the recognizer; ingest, queue recovery, WAV and worker IPC are real.
        if env::var_os("PODCAST_PERF_TEST_CHILD").is_none() {
            let config = dir.join("worker.json");
            let worker = serde_json::json!({"model": "synthetic", "program": "/bin/sh",
                "args": ["-c", r#"while read -r line; do echo '{"items":[]}'; done"#]});
            fs::write(
                &config,
                serde_json::json!({"transcribe": worker, "align": worker}).to_string(),
            )
            .unwrap();
            let result = Command::new(env::current_exe().unwrap())
                .args(["--exact", "speech::performance::tests::speech_performance_covers_create_ingest_and_resume_from_first_wav", "--nocapture"])
                .env("PODCAST_SPEECH_CONFIG", &config)
                .env("PODCAST_PERF_TEST_CHILD", dir.join("verified"))
                .status().unwrap();
            assert!(result.success() && dir.join("verified").is_file());
            return;
        }
        let source = dir.join("tone.wav");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:sample_rate=48000:duration=1"
                ])
                .arg(&source)
                .status()
                .unwrap()
                .success()
        );
        let items = || {
            vec![ImportMedia {
                input: source.clone(),
                stream: None,
                subtitle: None,
            }]
        };
        for label in ["off", "new", "blank", "interrupted"] {
            let inputs = if label == "blank" { vec![] } else { items() };
            let path = Store::create_project_in(dir, label, inputs, true).unwrap();
            if label == "interrupted" {
                let db = rusqlite::Connection::open(&path).unwrap();
                assert_eq!(
                    db.execute(
                        "UPDATE speech_chunks SET status='running' WHERE status='queued'",
                        []
                    )
                    .unwrap(),
                    1
                );
            }
            let store = Store::open(&path).unwrap();
            assert!(snapshot(&path, Action::Read).rows.is_empty());
            if label != "off" {
                snapshot(&path, Action::Start);
            }
            if label == "blank" {
                store.ingest_media(items(), true).unwrap();
            }
            store.speech_prepare().unwrap();
            store.speech_run().unwrap(); // same queue as desktop, without the post-job idle delay
            let report = snapshot(&path, Action::Stop);
            let timings = || crate::speech::timing::snapshot(&path);
            let frozen = timings();
            assert_eq!(frozen["state"], "finished", "{label}: {frozen}");
            for stage in ["prepare", "transcribe"] {
                assert_eq!(frozen["stages"][stage]["count"], 1);
                assert!(frozen["stages"][stage]["ms"].as_f64().unwrap() > 0.);
            }
            assert_eq!(frozen["waveform"]["count"], 0);
            if label == "off" {
                let asset = store.snapshot().unwrap().assets.remove(0);
                store.track_waveform(&asset, 0).unwrap();
                let wave = timings();
                assert_eq!(wave["waveform"]["count"], 1);
                assert_eq!(wave["elapsedMs"], frozen["elapsedMs"]);
                store.track_waveform(&asset, 0).unwrap();
                assert_eq!(wave, timings());
            } else {
                assert_eq!(frozen, timings());
            }
            if label == "off" {
                assert!(report.rows.is_empty());
                continue;
            }
            let rows = report.rows;
            assert_eq!(rows.len(), 2, "{label}");
            assert_eq!(
                (rows[0].event, rows[0].count, rows[0].first_count),
                ("transcribe", 1, 1)
            );
            assert_eq!((rows[1].event, rows[1].count), ("speech_audio_proxy", 1));
            assert_eq!(rows[0].audio_ms, Some(1000.));
            assert_eq!(rows[0].audio_ms, rows[1].audio_ms);
        }
        fs::write(env::var_os("PODCAST_PERF_TEST_CHILD").unwrap(), b"ok").unwrap();
    }

    #[test]
    fn isolates_projects_and_stages_and_copies_only_safe_aggregates() {
        if !available() {
            return;
        }
        let a = Path::new("/private/hidden-a.podedit");
        let b = Path::new("/private/hidden-b.podedit");
        let wav = Path::new("/private/audio.wav");
        snapshot(a, Action::Start);
        snapshot(b, Action::Start);
        let elapsed = |ms| Measurement(start().unwrap().0, Duration::from_millis(ms));
        let _a = enter(a);
        prepared(wav, 16_000, elapsed(10));
        let asr = Request::Transcribe {
            audio: wav,
            owned_start_ms: 0,
            owned_end_ms: 900,
        };
        received(&asr, Backend::Native, true, elapsed(200));
        {
            let _b = enter(b);
            received(
                &Request::Punctuate {
                    text: "个人内容"
                },
                Backend::Python,
                true,
                elapsed(7),
            );
        }
        received(&asr, Backend::Native, false, elapsed(100));
        received(
            &Request::Align {
                audio: wav,
                units: &['字'],
            },
            Backend::Native,
            true,
            elapsed(30),
        );
        received(
            &Request::Vad {
                audio: Path::new("other.wav"),
            },
            Backend::Configured,
            false,
            elapsed(20),
        );
        let report = snapshot(a, Action::Read);
        assert_eq!(report.rows.len(), 4);
        let row = &report.rows[0];
        assert_eq!(
            (row.event, row.count, row.first_count),
            ("transcribe", 2, 1)
        );
        assert_eq!(
            (row.mean_ms, row.p95_ms, row.warm_mean_ms),
            (150., 200., Some(100.))
        );
        assert_eq!(row.rtf, Some(0.15));
        assert_eq!(report.rows[1].event, "align");
        assert_eq!(report.rows[2].rtf, None);
        assert_eq!(report.rows[3].event, "speech_audio_proxy");
        let text = report.text();
        assert!(text.contains("P95(ms)") && text.contains("0.150"));
        assert!(
            !text.contains("private") && !text.contains("hidden") && !text.contains("audio.wav")
        );
        assert!(
            snapshot(a, Action::Clear).rows.is_empty() && snapshot(a, Action::Read).rows.is_empty()
        );
        let punc = snapshot(b, Action::Read);
        assert_eq!(punc.rows.len(), 1);
        assert!(!punc.text().contains("个人内容"));
        assert_eq!(punc.rows[0].warm_mean_ms, None);
        assert_eq!(punc.rows[0].rtf, None);
        assert!(snapshot(b, Action::Clear).text().contains("暂无样本"));
    }

    #[test]
    fn bounds_projects_and_samples_and_separates_backends() {
        let mut data = History::default();
        let sample = Sample {
            ms: 4.,
            first: false,
            audio_ms: None,
        };
        let key = (Stage::Align, Backend::Native);
        for i in 0..=PROJECTS {
            let path = PathBuf::from(i.to_string());
            data.update(&path, Action::Start);
            data.add(&path, key.clone(), sample);
        }
        assert_eq!(data.0.len(), PROJECTS);
        assert!(data.find(Path::new("0")).is_none());
        let target = Path::new("2");
        for i in 1..=LIMIT {
            data.add(
                target,
                key.clone(),
                Sample {
                    ms: i as f64,
                    ..sample
                },
            );
        }
        data.add(target, (Stage::Align, Backend::Python), sample);
        let report = Report::from_groups(data.update(target, Action::Read));
        assert_eq!(report.rows.len(), 2);
        assert_eq!(report.rows[0].count, LIMIT);
        assert_eq!(report.rows[0].p95_ms, 122.);
        assert_eq!(report.rows[0].mean_ms, 64.5);
        assert_eq!(report.rows[1].count, 1);
    }
}
