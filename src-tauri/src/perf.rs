//! Explicit, headless CLI comparisons. Each trial owns a fresh disposable store,
//! worker set and project PCM cache. Only the source file and installed models
//! are shared read-only. No source path, content or transcript hash in reports.
pub(crate) mod asr;
mod matrix;
pub mod preset;
mod schedule;
pub(crate) mod scope;
pub(crate) mod timeline;

use crate::{
    components,
    live::{Error, Result, Store},
    media::{self, Word},
    project::speech_jobs::SpeechEvent,
    speech::performance,
    timeline::EditCommand,
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    path::Path,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

fn ms(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64() * 1000.
}
fn order(pairs: usize) -> Vec<bool> {
    (0..pairs).flat_map(|i| [i % 2 == 1, i % 2 == 0]).collect()
}

struct Output {
    words: Vec<Word>,
    counts: Value,
    cuts: Vec<(i64, i64)>,
}
impl Output {
    fn compare(&self, other: &Self) -> Value {
        let words = self
            .words
            .iter()
            .map(|w| &w.text)
            .eq(other.words.iter().map(|w| &w.text));
        let stamps = |w: &Word| (w.start_us, w.end_us, w.character_timed);
        json!({
            "words": words,
            "timestamps": self.words.iter().map(stamps).eq(other.words.iter().map(stamps)),
            "cuts": self.cuts == other.cuts,
            "jobCounts": self.counts == other.counts
        })
    }
}

fn collect(store: &Store, asset: &str, stream: usize) -> Result<Output> {
    let counts = store.perf_counts(asset, stream)?;
    let words = match store.track_document(asset, stream) {
        Ok(document) => document.words,
        Err(error) if error.code == "ALIGNMENT_NOT_READY" => Vec::new(),
        Err(error) => return Err(error),
    };
    if words.is_empty() {
        return Err(if counts["failed"] != 0 {
            Error::new("PERF_WORKER", "语音任务失败，未获得有效转写，不能比较。")
        } else {
            Error::new(
                "PERF_NO_TRANSCRIPT",
                "没有已提交的转写，不能比较。请使用有人声的本地录音。",
            )
        });
    }
    Ok(Output {
        words,
        counts,
        cuts: store.perf_cuts(asset, stream)?,
    })
}

#[cfg(target_os = "macos")]
fn capacity(root: &Path, us: u64) -> Result<()> {
    let stat = rustix::fs::statvfs(root)
        .map_err(|_| Error::new("PERF_SPACE", "无法检查临时目录剩余空间。"))?;
    let available = stat.f_bavail.saturating_mul(stat.f_frsize);
    let pcm = us.div_ceil(1_000_000) * 48_000 * 2 * 4;
    if available < pcm * 2 + (1 << 30) {
        return Err(Error::new(
            "PERF_SPACE",
            "临时空间不足，请缩短素材或释放空间后重试。",
        ));
    }
    Ok(())
}

fn run(
    input: &Path,
    stream: usize,
    root: &Path,
    trial: &Arc<scope::Trial>,
    duration: u64,
) -> Result<(Value, Output)> {
    let initial_cpu = schedule::cpu();
    let trace = trial.timeline.as_ref();
    let setup = trace.map_or_else(Instant::now, |t| t.begin());
    let mut stage_start = setup;
    let mut stage = |label| {
        if let Some(t) = trace {
            let now = Instant::now();
            t.stage("setup", label, stage_start, now, None);
            stage_start = now;
        }
    };
    let path = root.join("trial.podedit");
    let store = Store::create_empty(&path)?;
    store.timeline_compose(store.snapshot()?.revision, vec![])?;
    stage("create");
    let asset = store.add_asset(input, Some(stream))?;
    stage("probe_register");
    store.timeline_edit(
        store.snapshot()?.revision,
        EditCommand::InsertAsset {
            asset_id: asset.id.clone(),
            stream: Some(stream),
            at_frame: 0,
        },
    )?;
    stage("insert");
    store.speech_enqueue(&asset.id, stream)?;
    stage("enqueue");
    scope::check()?;
    let setup_ms = ms(setup.elapsed());
    let first = Cell::new(None);
    let run_queue = || {
        let clock = Instant::now();
        let ((result, wall), stages) = performance::full::measure(&path, clock, || {
            let result = store.speech_run_measured(|event| {
                if matches!(event, SpeechEvent::TranscriptSaved { .. }) {
                    let at = Instant::now();
                    if trace.is_some() {
                        timeline::saved(at);
                    }
                    if first.get().is_some() {
                        return;
                    }
                    let elapsed = ms(at.duration_since(clock));
                    if store
                        .track_document(&asset.id, stream)
                        .is_ok_and(|doc| doc.words.iter().any(|w| !w.text.trim().is_empty()))
                    {
                        first.set(Some((at, elapsed)));
                        eprintln!("  首段已写入：{:.3} 秒", elapsed / 1000.);
                    }
                }
            });
            let end = Instant::now();
            if let Some(t) = trace {
                t.stage("queue", "speech", clock, end, Some(stream));
            }
            (result, ms(end.duration_since(clock)))
        });
        (result, wall, stages)
    };
    let (result, wall, stages) = if let Some(t) = trace {
        // Match the editor: one independent scan lane, in media-track order.
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| -> Result<_> {
            let scan = std::thread::Builder::new()
                .name("perf-waveform".into())
                .spawn_scoped(scope, || {
                    let _scope = scope::enter(trial.clone(), true);
                    timeline::waves(&store, &asset, t)
                })
                .map_err(|_| Error::new("PERF_WAVEFORM", "无法启动波形任务。"))?;
            let _done = &done;
            let seek = trial.seek.then(|| {
                scope.spawn(|| {
                    let _scope = scope::enter(trial.clone(), false);
                    schedule::seek(&path, &asset, stream, trial, _done)
                })
            });
            let result = run_queue();
            done.store(true, Ordering::Release);
            if let Some(handle) = seek {
                handle
                    .join()
                    .map_err(|_| Error::new("PERF_SEEK", "跳听探针中断。"))??;
            }
            scan.join()
                .map_err(|_| Error::new("PERF_WAVEFORM", "波形任务未完成。"))??;
            Ok(result)
        })?
    } else {
        run_queue()
    };
    scope::check()?;
    result?;
    let output = collect(&store, &asset.id, stream)?;
    if !trial.count.nonzero_audio.load(Ordering::Relaxed) {
        return Err(Error::new(
            "PERF_NO_TRANSCRIPT",
            "语音输入全为静音，无法比较。请选择有人声的音轨。",
        ));
    }
    let (first_at, first) = first
        .get()
        .ok_or_else(|| Error::new("PERF_NO_TRANSCRIPT", "未观察到有效的首段写入。"))?;
    let count = &trial.count;
    let launches = count.launches.load(Ordering::Relaxed);
    let warmed = count.warmed.load(Ordering::Relaxed);
    eprintln!(
        "  完成：{:.3} 秒，PCM 解码启动 {} 次，预读发布 {} 块，失败 {}，待核对 {}。",
        wall / 1000.,
        launches,
        warmed,
        output.counts["failed"],
        output.counts["review"]
    );
    let mut row = json!({
        "pipeline":trial.pipeline,
        "prefetch":trial.prefetch, "setupMs":setup_ms, "wallMs":wall, "firstTextMs":first,
        "rtf":wall*1000./duration as f64, "stages":stages, "jobs":output.counts,
        "wordCount":output.words.len(), "asrWindowCount":output.cuts.len(),
        "pcmDecoderLaunches":launches,
        "prefetchDecoderLaunches":count.background_launches.load(Ordering::Relaxed),
        "prefetchedBlocks":warmed,
    });
    if trial.fa_probe.is_some() {
        row["issues"] = store.perf_issues(&asset.id, stream)?;
    }
    if let Some(t) = trace {
        row["timeline"] = t.report(first_at);
        row["cpuMs"] = json!(initial_cpu.zip(schedule::cpu()).map(|(a, b)| b - a));
        row["schedule"] = schedule::settings(trial, &row["stages"]);
    }
    Ok((row, output))
}

fn median(mut numbers: Vec<f64>) -> f64 {
    numbers.sort_unstable_by(f64::total_cmp);
    (numbers[(numbers.len() - 1) / 2] + numbers[numbers.len() / 2]) / 2.
}

#[derive(Clone, Copy, PartialEq)]
pub enum Comparison<'a> {
    Matrix(&'a str),
    #[doc(hidden)]
    Preset(bool),
    Prefetch,
    AsrThreads,
    Ort,
    Timeline,
    Pipeline,
    PipelineSeek,
}
fn compare(
    input: &Path,
    selected: Option<usize>,
    pairs: usize,
    mode: Comparison<'_>,
) -> Result<Value> {
    let embedded = matches!(mode, Comparison::Preset(_));
    let plan = if let Comparison::Preset(quick) = mode {
        preset::check(quick)?;
        matrix::parse(preset::plan(quick))?
    } else if let Comparison::Matrix(spec) = mode {
        let cases = matrix::parse(spec)?;
        if option_env!("PODCAST_DIAG_FA").is_none() {
            return Err(asr::unavailable());
        }
        cases
    } else {
        vec![]
    };
    let matrix = !plan.is_empty();
    let threads = mode == Comparison::AsrThreads;
    let ort = mode == Comparison::Ort;
    let timed = mode == Comparison::Timeline;
    let compare_pipeline = matches!(mode, Comparison::Pipeline | Comparison::PipelineSeek);
    let diagnostic = ort || threads;
    if timed && pairs != 1 {
        return Err(Error::new(
            "PERF_ARGUMENT",
            "--timeline 固定一组时间线和独立语音对照。",
        ));
    }
    if diagnostic && !asr::ready() {
        return Err(asr::unavailable());
    }
    if !(1..=4).contains(&pairs) {
        return Err(Error::new(
            "PERF_ARGUMENT",
            "--pairs 仅支持 1 到 4，默认 2。",
        ));
    }
    if !input.is_file() {
        return Err(Error::new("PERF_INPUT", "请指定可读的本地录音文件。"));
    }
    if std::env::var_os("PODCAST_SPEECH_CONFIG").is_some() {
        return Err(Error::new(
            "PERF_OVERRIDE",
            "当前进程指定了自定义语音配置，无法保证原生后端。",
        ));
    }
    #[cfg(target_os = "macos")]
    let _signals = scope::interruptible()?;
    let input = input
        .canonicalize()
        .map_err(|_| Error::new("PERF_INPUT", "无法读取本地录音。"))?;
    let identity = || -> Result<_> {
        let meta = input
            .metadata()
            .map_err(|_| Error::new("PERF_INPUT", "素材不可读。"))?;
        Ok((
            crate::agent::identity(&input)?,
            meta.len(),
            meta.modified().ok(),
        ))
    };
    let start_id = identity()?;
    let info = media::probe(&input)
        .map_err(|_| Error::new("PERF_INPUT", "无法解析素材，请检查音轨及本地媒体工具。"))?;
    let stream = selected.unwrap_or(info.primary_stream_index);
    let track = info
        .tracks
        .iter()
        .find(|track| track.stream_index == stream)
        .ok_or_else(|| Error::new("PERF_STREAM", "找不到所选音频流。"))?;
    let duration = info.duration_us.or(track.duration_us).unwrap_or_default();
    if !(1..=1_800_000_000).contains(&duration) {
        return Err(Error::new(
            "PERF_DURATION",
            "请使用时长可识别且不超过 30 分钟的素材。",
        ));
    }
    if (ort || timed || compare_pipeline) && duration > 600_000_000 {
        return Err(Error::new(
            "PERF_DURATION",
            "时间线和 ORT 诊断限 10 分钟以内。",
        ));
    }
    if matrix && duration > 600_000_000 && plan.len() > 6 {
        return Err(Error::new("PERF_DURATION", "长片诊断每次最多 6 轮。"));
    }
    let duration = duration as u64;
    let _usage = components::usage_guard()?;
    eprintln!("正在检查本机原生 ONNX 组件…");
    let route = components::profiles::benchmark()?;
    if matrix && (route.vad.is_none() || route.punctuate.is_none()) {
        return Err(Error::new(
            "PERF_BACKEND",
            "矩阵需要已安装的原生 VAD 与标点组件。",
        ));
    }
    if embedded {
        preset::verify_runtime(&route.runtime)?;
    }
    let mut rounds = Vec::new();
    let mut baseline: Option<Output> = None;
    let mut previous: Option<Output> = None;
    let mut equal = true;
    let mut partial = false;
    let mut times: [Vec<f64>; 2] = Default::default();
    let mut first: [Vec<f64>; 2] = Default::default();
    let schedule = if matrix {
        vec![true; plan.len()]
    } else {
        order(pairs)
    };
    let rounds_total = schedule.len();
    for (index, variant) in schedule.into_iter().enumerate() {
        let case = plan.get(index);
        let prefetch = timed || compare_pipeline || diagnostic || variant;
        let mut builder = tempfile::Builder::new();
        builder.prefix("podcast-perf-speech-");
        let temp = if ort || embedded {
            builder.tempdir_in("/private/tmp")
        } else {
            builder.tempdir()
        }
        .map_err(|_| Error::new("PERF_SPACE", "无法创建独立的临时项目。"))?;
        let mut asr = diagnostic
            .then(|| asr::Diagnostic::pinned(&route.runtime, threads && variant))
            .transpose()?;
        if ort
            && variant
            && let Some(diag) = &mut asr
        {
            diag.ort = Some(asr::ort::Profile::create(temp.path())?);
        }
        let fa_probe = ((matrix || compare_pipeline) && option_env!("PODCAST_DIAG_FA").is_some())
            .then(|| asr::Diagnostic::pinned(&route.runtime, false))
            .transpose()?;
        #[cfg(target_os = "macos")]
        let fa_probe = if embedded {
            Some(asr::Diagnostic::bundled(&route.runtime, temp.path())?)
        } else {
            fa_probe
        };
        let trial = Arc::new(scope::Trial {
            route: route.clone(),
            asr,
            asr_threads: case.map_or(4, |c| c.asr),
            windows: case.map_or(1, |c| c.windows),
            align_threads: if let Some(c) = case {
                c.align
            } else if compare_pipeline && variant {
                match option_env!("PODCAST_DIAG_FA") {
                    Some("1") => 1,
                    Some("2") => 2,
                    _ => 4,
                }
            } else {
                4
            },
            fa_probe,
            seek: case.is_some_and(|c| c.seek) || mode == Comparison::PipelineSeek,
            pipeline: if matrix || compare_pipeline {
                variant
            } else {
                timed && crate::project::speech_jobs::pipeline_default()
            },
            timeline: (matrix || compare_pipeline || (timed && !variant))
                .then(timeline::Trace::new),
            prefetch,
            deadline: Instant::now() + Duration::from_secs(90 + duration.div_ceil(1_000_000) * 2),
            count: Default::default(),
        });
        let _scope = scope::enter(trial.clone(), false);
        scope::check()?;
        #[cfg(target_os = "macos")]
        capacity(temp.path(), duration)?;
        eprintln!(
            "[{}/{}] 预读 {}{} · 新项目和新语音进程",
            index + 1,
            rounds_total,
            if prefetch { "ON" } else { "OFF" },
            trial
                .asr
                .as_ref()
                .map(|d| format!(" · ASR {} 线程", d.threads))
                .unwrap_or_default()
        );
        if ort {
            eprintln!("  ONNX Runtime 轨迹 {}", if variant { "ON" } else { "OFF" });
        }
        if let Some(case) = case {
            eprintln!(
                "  流水 · 提前 {} 窗，转写 {} / 对齐 {} / VAD 1 / 标点 1，静音跳听 {}",
                case.windows, case.asr, case.align, case.seek
            );
        }
        if compare_pipeline {
            eprintln!(
                "  时间线 · {} + 波形",
                if variant {
                    "多级流水"
                } else {
                    "串行基线"
                }
            );
        }
        if timed {
            eprintln!(
                "{}",
                if variant {
                    "  仅语音对照"
                } else {
                    "  时间线 · 并发扫描各轨波形"
                }
            );
        }
        let pending =
            run(&input, stream, temp.path(), &trial, duration).and_then(|(mut row, output)| {
                if let Some(diag) = &trial.asr {
                    row["asrDiagnostic"] = diag.report(&row["stages"])?;
                }
                Ok((row, output))
            });
        temp.close()
            .map_err(|_| Error::new("PERF_CLEANUP", "临时目录未能完全回收，已停止对比。"))?;
        let (mut row, result) = pending?;
        if trial.count.bad_receipt.load(Ordering::Relaxed) {
            return Err(asr::unavailable());
        }
        if let Some(case) = case {
            matrix::describe(&mut row, *case)?;
            if embedded {
                preset::receipt(&row, *case)?;
            }
        }
        if start_id != identity()? || components::profiles::benchmark()?.identity != route.identity
        {
            return Err(Error::new(
                "PERF_CHANGED",
                "素材或语音配置已改变，停止比较。",
            ));
        }
        let same = baseline.as_ref().map(|before| before.compare(&result));
        equal &= same
            .as_ref()
            .is_none_or(|v| v.as_object().unwrap().values().all(|b| b == true));
        partial |= result.counts["failed"] != 0
            || result.counts["review"] != 0
            || result.counts["cancelled"] != 0;
        times[variant as usize].push(row["wallMs"].as_f64().unwrap());
        first[variant as usize].push(row["firstTextMs"].as_f64().unwrap());
        row["matchesFirst"] = json!(same);
        if matrix {
            row["timingVsFirst"] = json!(baseline.as_ref().map(|b| b.timing_delta(&result)));
            row["timingVsPrevious"] = json!(
                previous
                    .as_ref()
                    .or(baseline.as_ref())
                    .map(|b| b.timing_delta(&result))
            );
            if same.as_ref().is_some_and(|m| m["timestamps"] == false) {
                eprintln!("  时标差异（相对本组首轮）：{}", row["timingVsFirst"]);
            }
            eprintln!(
                "  本轮总计 {:.3}s · 首段 {:.3}s · 文字/时间/切段/任务: {}",
                row["timeline"]["total_us"].as_u64().unwrap_or(0) as f64 / 1e6,
                row["timeline"]["first_text_us"].as_u64().unwrap_or(0) as f64 / 1e6,
                row["matchesFirst"]
            );
        }
        rounds.push(row);
        if baseline.is_none() {
            baseline = Some(result);
        } else if matrix {
            previous = Some(result);
        }
    }
    if matrix {
        return Ok(json!({
            "kind":"speech","comparison":"pipelineMatrix","arch":std::env::consts::ARCH,
            "version":env!("CARGO_PKG_VERSION"),"build":if cfg!(debug_assertions){"debug"}else{"release"},"backend":"onnx-cpu",
            "profile":route.identity.as_ref(),"stream":stream,"durationUs":duration,
            "freshProjectCache":true,"freshWorkers":true,"osCacheFlushed":false,
            "keepWarm":false,"rounds":rounds,"matches":equal,"hasFailuresOrReview":partial
        }));
    }
    let [off, on] = times.map(median);
    let [off_first, on_first] = first.map(median);
    let [a, b] = if compare_pipeline {
        ["串行", "流水"]
    } else if timed {
        ["含波形", "仅语音"]
    } else if ort {
        ["未分析", "含分析开销"]
    } else if threads {
        ["4 线程", "6 线程"]
    } else {
        ["OFF", "ON"]
    };
    eprintln!(
        "中位耗时：{a} {:.3} 秒 / {b} {:.3} 秒；首段 {a} {:.3} 秒 / {b} {:.3} 秒。",
        off / 1000.,
        on / 1000.,
        off_first / 1000.,
        on_first / 1000.
    );
    eprintln!(
        "文字、时间戳、ASR 窗口与任务计数：{}。{}",
        if equal {
            "一致"
        } else {
            "存在差异，不宜直接比较"
        },
        if partial {
            "有失败、待核对或取消的任务，请参阅报告。"
        } else {
            ""
        }
    );
    Ok(json!({
        "kind":"speech", "arch":std::env::consts::ARCH, "version":env!("CARGO_PKG_VERSION"),
        "build":if cfg!(debug_assertions) {"debug"} else {"release"},
        "backend":"onnx-cpu","profile":route.identity.as_ref(),
        "workerThreadDefaults":{"transcribe":4,"align":4,"vad":1,"punctuate":1},
        "stream":stream,"durationUs":duration, "pairs":pairs, "freshProjectCache":true,
        "freshWorkers":true, "osCacheFlushed":false, "keepWarm":false,
        "rounds":rounds,"matches":equal, "hasFailuresOrReview":partial,
        "comparison":if compare_pipeline {"pipeline"}else if timed {"timeline"}else if ort {"ortProfile"} else if threads {"asrThreads"} else {"prefetch"},
        "median":if timed {json!({"withWaveQueueMs":off,"speechOnlyQueueMs":on,"withWaveFirstTextMs":off_first,"speechOnlyFirstTextMs":on_first})}else if threads {
            json!({"fourMs":off,"sixMs":on,"fourFirstTextMs":off_first,"sixFirstTextMs":on_first})
        } else { json!({"offMs":off, "onMs":on, "offFirstTextMs":off_first, "onFirstTextMs":on_first}) },
    }))
}

pub fn speech(
    input: &Path,
    stream: Option<usize>,
    pairs: usize,
    mode: Comparison<'_>,
) -> Result<Value> {
    // Do not surface FFmpeg, SQLite or worker diagnostics containing local paths
    // or content. The stable perf errors above are deliberately path-free.
    compare(input, stream, pairs, mode).map_err(|error| match error.code {
        code if code.starts_with("PERF_") => error,
        "COMPONENT_BUSY" => Error::new("PERF_BUSY", "组件正在更改，稍后重试。"),
        _ => Error::new(
            "PERF_FAILED",
            "本地对比未完成，请检查素材、空间和原生语音组件。",
        ),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::speech::Request;

    pub(crate) fn trial() -> scope::Trial {
        scope::Trial {
            prefetch: false,
            pipeline: false,
            seek: false,
            fa_probe: None,
            align_threads: 4,
            asr_threads: 4,
            windows: 1,
            asr: None,
            timeline: None,
            route: components::profiles::Route {
                runtime: "test-runtime".into(),
                sensevoice: Some("test-asr".into()),
                align: Some("test-align".into()),
                vad: Some("test-vad".into()),
                punctuate: None,
                identity: "verified-model".into(),
            },
            deadline: Instant::now() + Duration::from_secs(10),
            count: Default::default(),
        }
    }

    #[test]
    fn crossed_trial_order_and_medians() {
        assert_eq!(order(1), [false, true]);
        assert_eq!(order(2), [false, true, true, false]);
        assert_eq!(order(3), [false, true, true, false, false, true]);
        assert_eq!(median(vec![6., 1., 3., 2.]), 2.5);
        assert_eq!(median(vec![6., 1., 3.]), 3.);
    }

    #[test]
    fn only_the_measured_queue_and_its_helper_share_counters_and_deadline() {
        let mut t = trial();
        t.deadline = Instant::now();
        let t = Arc::new(t);
        {
            let _scope = scope::enter(t.clone(), false);
            assert_eq!(scope::check().unwrap_err().code, "PERF_TIMEOUT");
            scope::launched();
            let t2 = t.clone();
            std::thread::spawn(move || {
                assert!(!scope::active());
                scope::launched();
                let _guard = scope::enter(t2, true);
                scope::launched();
                scope::warmed(4);
            })
            .join()
            .unwrap();
            assert_eq!(t.count.launches.load(Ordering::Relaxed), 2);
            assert_eq!(t.count.background_launches.load(Ordering::Relaxed), 1);
            assert_eq!(t.count.warmed.load(Ordering::Relaxed), 4);
        }
        assert!(!scope::active());
        assert!(scope::check().is_ok());
    }

    #[test]
    fn zero_only_proxies_are_not_valid_speech_benchmarks() {
        let t = Arc::new(trial());
        let _scope = scope::enter(t.clone(), false);
        scope::observe_pcm16(&[0; 640]);
        assert!(!t.count.nonzero_audio.load(Ordering::Relaxed));
        scope::observe_pcm16(&[0, 1]);
        scope::observe_pcm16(&[0; 640]);
        assert!(t.count.nonzero_audio.load(Ordering::Relaxed));
    }

    #[test]
    fn full_cli_sample_set_never_wraps_or_arms_desktop() {
        let path = Path::new("private-fixture.podedit");
        let _scope = scope::enter(Arc::new(trial()), false);
        let (_, report) = performance::full::measure(path, Instant::now(), || {
            let _queue = performance::enter(path);
            for _ in 0..257 {
                let timer = performance::start().unwrap();
                performance::prepared(Path::new("private-audio"), 16000, timer.elapsed());
            }
            performance::full::sent(&Request::Vad {
                audio: Path::new("private-audio"),
            });
            let _other = performance::enter(Path::new("unrelated"));
            assert!(performance::start().is_none());
        });
        assert_eq!(report["successful"][0]["count"], 257);
        assert_eq!(report["successful"][0]["audioMs"], 257000.);
        assert_eq!(report["requests"][0]["count"], 1);
        assert!(!report.to_string().contains("private-"));
        assert!(performance::start().is_none());
    }

    #[test]
    fn timestamps_and_window_boundaries_compared_without_exporting_text() {
        let expected = || Output {
            words: vec![Word {
                id: "id".into(),
                text: "confidential".into(),
                start_us: 0,
                end_us: 420,
                character_timed: true,
            }],
            cuts: vec![(1, 500)],
            counts: json!({"done":1}),
        };
        let a = expected();
        let mut b = expected();
        b.words[0].end_us += 1;
        b.cuts[0].0 = 2;
        let result = a.compare(&b);
        assert_eq!(result["words"], true);
        assert_eq!(result["timestamps"], false);
        assert_eq!(result["cuts"], false);
        assert!(!result.to_string().contains("confidential"));
        let dt = a.timing_delta(&b);
        assert_eq!(dt["changedEnds"], 1);
        assert_eq!(dt["maxDeltaUs"], 1);
        assert_eq!(dt["flagsChanged"], 0);
        assert!(!dt.to_string().contains("confidential"));
        b = expected();
        b.words[0].character_timed = false;
        let delta = a.timing_delta(&b);
        assert_eq!(delta["maxDeltaUs"], 0);
        assert_eq!(delta["flagOnly"], 1);
        b.words[0].text.clear();
        assert_eq!(a.timing_delta(&b), Value::Null);
    }
}
