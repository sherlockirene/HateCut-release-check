//! Opt-in, headless PCM probes only. No device, audio session or GUI.
use super::*;
use crate::pcm_cache::{self, FRAME_BYTES, Jump, PlaybackPressure, StreamingPcm};
use std::sync::atomic::AtomicBool;

pub(super) fn settings(t: &scope::Trial, stages: &Value) -> Value {
    let mut loaded = json!({});
    for (op, n) in [
        ("transcribe", t.asr_threads),
        ("align", t.align_threads),
        ("vad", 1),
        ("punctuate", 1),
    ] {
        if stages["successful"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|r| r["event"] == op && r["count"].as_u64().is_some_and(|v| v > 0))
        }) {
            loaded[op] = json!(n);
        }
    }
    let mut worker_peak = json!({});
    for (i, op) in ["transcribe", "align", "vad", "punctuate"]
        .into_iter()
        .enumerate()
    {
        let n = t.count.worker_peak[i].load(Ordering::Relaxed);
        if n > 0 {
            worker_peak[op] = json!(n);
        }
    }
    json!({
        "workerPeakRssBytes":worker_peak,
        "threads":loaded,"evidence":if t.fa_probe.is_some(){"worker_reply"}else{"native_source_defaults"},
        "workerSha256":t.fa_probe.as_ref().map(|m|m.digest),
        "separateProcesses":true,"modelCallsPerLane":1,"lookaheadWindows":t.windows,
        "jump":"latest_only","simulatedSeek":t.seek,"pcmDecoderThreads":null,
        "waveform":{"tracksAtOnce":1,"decoderThreads":1,"filterThreads":1}
    })
}

#[cfg(target_os = "macos")]
pub(super) fn cpu() -> Option<f64> {
    fn elapsed(who: i32) -> Option<f64> {
        let mut data = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: successful getrusage fills this process-local buffer.
        let r = unsafe {
            if libc::getrusage(who, data.as_mut_ptr()) != 0 {
                return None;
            }
            data.assume_init()
        };
        Some(
            (r.ru_utime.tv_sec + r.ru_stime.tv_sec) as f64 * 1000.
                + (r.ru_utime.tv_usec + r.ru_stime.tv_usec) as f64 / 1000.,
        )
    }
    Some(elapsed(libc::RUSAGE_SELF)? + elapsed(libc::RUSAGE_CHILDREN)?)
}
#[cfg(not(target_os = "macos"))]
pub(super) fn cpu() -> Option<f64> {
    None
}

pub(super) fn seek(
    project: &Path,
    asset: &media::Asset,
    stream: usize,
    trial: &scope::Trial,
    done: &AtomicBool,
) -> Result<()> {
    let root = pcm_cache::directory(project);
    let frames = crate::wave::source_frames(asset)?;
    let samples = crate::wave::RATE / 20;
    if frames < samples * 20 {
        return Ok(());
    }
    let mut jump = Jump::default();
    for (n, proportion) in [(2, 7), (6, 8), (10, 9)] {
        while trial.count.transcriptions.load(Ordering::Relaxed) < n {
            if done.load(Ordering::Acquire) {
                return Ok(());
            }
            scope::check()?;
            std::thread::sleep(Duration::from_millis(3));
        }
        // Keep the hand-off reproducible yet avoid occupying the playback
        // budget before the speculative worker even starts its ordinary batch.
        std::thread::sleep(Duration::from_millis(65));
        if done.load(Ordering::Acquire) {
            return Ok(());
        }
        let start = frames * proportion / 10;
        let mut a = vec![0; (samples * FRAME_BYTES) as usize];
        let mut b = vec![0; a.len()];
        let us = |n: u64| n * 1_000_000 / crate::wave::RATE;
        for (label, data) in [("jump", &mut a), ("repeat", &mut b)] {
            let mut span = timeline::audio("seek", label, stream, us(start)..us(start + samples));
            let _pressure = PlaybackPressure::preparing(&root);
            let mut r = StreamingPcm::new(&root, asset, stream)?;
            if !r.is_indexed() {
                return Err(Error::new("PERF_SEEK", "跳听对照仅支持可索引音轨。"));
            }
            // Only a missing requested block enters await_block's activity
            // callback. Ignore adjacent speculative playback prefetch.
            let mut miss = false;
            r.read_jump(&mut jump, start, data, scope::cancelled, |active| {
                miss |= active.is_some_and(|part| part.start < start + samples && part.end > start)
            })?;
            timeline::seek_status(&mut span, miss);
        }
        if a != b {
            return Err(Error::new("PERF_SEEK", "重复跳職取音不一致。"));
        }
    }
    Ok(())
}
#[cfg(all(test, unix))]
mod overlap_test {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    // A bounded rendezvous makes this a dependency test instead of a
    // speed threshold. No network, installed model, speaker or real project.
    #[test]
    fn indexed_queue_runs_lookahead_and_three_independent_model_lanes() {
        overlap(1)
    }

    #[test]
    fn two_exact_windows_are_ready_before_a_returns_without_freezing_a_future_cut() {
        overlap(2)
    }

    fn overlap(windows: u8) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("test.wav");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=r=48000:d=65"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let command = root.path().join("podcast-speech");
        fs::write(&command,r#"#!/usr/bin/env python3
import sys, json, time
from pathlib import Path
root=Path(__file__).parent
def rendezvous(*names):
    limit=time.monotonic()+5
    while not all((root/n).exists() for n in names):
        if time.monotonic()>limit: raise ValueError('no overlap')
        time.sleep(.005)
for n, line in enumerate(sys.stdin,1):
    q=json.loads(line)
    op=q['op']
    (root/(op+str(n))).touch()
    if op=='vad':
        res={'spans':[{'startMs':0,'endMs':7000},{'startMs':7500,'endMs':9000}]}
    if op=='transcribe':
        if n==1: rendezvous('vad2','b_ready')
        if n==2: rendezvous('align1','punctuate1')
        if n==3: rendezvous('align2','punctuate2')
        off=q['ownedStartMs']
        res={'items':[dict(text='甲',startMs=off+300,endMs=off+500)]}
        if n==1:res['items'].append(dict(text='乙',startMs=off+17000,endMs=off+17200))
    if op=='align':
        if n==1:rendezvous('transcribe2')
        if n==2:rendezvous('transcribe3','punctuate2')
        assert all(s in '甲乙' for s in q['units'])
        res={'items':[dict(text=c,startMs=300 if i==0 else 17000,endMs=500 if i==0 else 17200) for i,c in enumerate(q['units'])]}
    if op=='punctuate':
        if n==1:rendezvous('transcribe2')
        if n==2:rendezvous('transcribe3','align2')
        res={'text':q['text']+'。'}
    print(json.dumps(res),flush=True)
"#).unwrap();
        fs::set_permissions(&command, fs::Permissions::from_mode(0o700)).unwrap();
        let mut trial = super::super::tests::trial();
        trial.deadline = Instant::now() + Duration::from_secs(25);
        trial.route.runtime = root.path().to_owned();
        trial.windows = windows;
        trial.route.punctuate = Some("fake-punctuation".into());
        trial.prefetch = true;
        trial.pipeline = true;
        trial.timeline = Some(timeline::Trace::new());
        let trial = Arc::new(trial);
        let _scope = scope::enter(trial.clone(), false);
        // A returns only after the next real model input exists. Merely
        // prefetching PCM or sending B's VAD request cannot release A.

        let done = AtomicBool::new(false);
        let (row, out) = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    if trial.timeline.as_ref().unwrap().ready_count() > usize::from(windows) {
                        let db = rusqlite::Connection::open_with_flags(
                            root.path().join("trial.podedit"),
                            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                        )
                        .unwrap();
                        let frozen: i64 = db
                            .query_row(
                                "SELECT COUNT(*) FROM speech_asr_windows WHERE version=3",
                                [],
                                |r| r.get(0),
                            )
                            .unwrap();
                        assert_eq!(
                            frozen, 1,
                            "only A may be frozen before the first transcript"
                        );
                        assert_eq!(
                            trial.timeline.as_ref().unwrap().ready_count(),
                            usize::from(windows) + 1
                        );
                        let key = root.path().join("trial.podedit");
                        let timing = crate::speech::timing::snapshot(&key);
                        assert_eq!(timing["state"], "running");
                        assert_eq!(timing["stages"]["transcribe"]["running"], 1);
                        fs::write(root.path().join("b_ready"), []).unwrap();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(4));
                }
            });
            let result = run(&path, 0, root.path(), &trial, 65_000_000);
            done.store(true, Ordering::Release);
            result.unwrap()
        });
        let events = row["timeline"]["events"].as_array().unwrap();
        let lane = |name: &str| {
            events
                .iter()
                .filter(|e| e["lane"] == name)
                .collect::<Vec<_>>()
        };
        let asr = lane("asr");
        assert!(asr.len() >= 3);
        let timing = crate::speech::timing::snapshot(&root.path().join("trial.podedit"));
        assert_eq!(timing["state"], "finished");
        assert_eq!(timing["waveform"]["count"], 1);
        for (stage, role) in [
            ("transcribe", "asr"),
            ("align", "align"),
            ("punctuate", "punctuate"),
        ] {
            assert_eq!(timing["stages"][stage]["count"], lane(role).len());
            assert_eq!(timing["stages"][stage]["running"], 0);
        }
        assert!(timing["stages"]["vad"]["count"].as_u64().unwrap() >= lane("vad").len() as u64);
        assert!(timing["stages"]["prepare"]["count"].as_u64().unwrap() >= asr.len() as u64);
        let (a, b, c) = (asr[0], asr[1], asr[2]);
        let owners = |e: &Value| {
            e["owner_ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap())
                .collect::<Vec<_>>()
        };
        let ready = lane("input_ready")
            .into_iter()
            .find(|x| x["id"] == b["id"])
            .unwrap();
        assert!(ready["start_us"].as_u64() < a["end_us"].as_u64());
        let c_ready = lane("input_ready")
            .into_iter()
            .find(|e| e["id"] == c["id"])
            .unwrap();
        assert_eq!(
            c_ready["start_us"].as_u64() < a["end_us"].as_u64(),
            windows == 2
        );
        assert_eq!(c_ready["source_start_us"], c["source_start_us"]);
        assert_eq!(c_ready["source_end_us"], c["source_end_us"]);
        assert_eq!(lane("input_ready").len(), asr.len());
        assert_eq!(lane("vad").len(), asr.len() - 1);
        let f = lane("align");
        assert_eq!(owners(f[0]), owners(a));
        assert!(f[0]["end_us"].as_u64() >= b["start_us"].as_u64());
        let fa = f.into_iter().find(|i| owners(i) == owners(b)).unwrap();
        let p = lane("punctuate")
            .into_iter()
            .find(|i| owners(i) == [owners(a), owners(b)].concat())
            .unwrap();
        let trio = [c, fa, p];
        assert!(
            trio.iter().map(|v| v["start_us"].as_u64()).max()
                < trio.iter().map(|v| v["end_us"].as_u64()).min()
        );
        assert!(out.words.iter().all(|w| w.character_timed));
        assert_eq!(out.counts["failed"], 0);
        assert_eq!(out.counts["running"], 0);
    }
    #[test]
    fn pausing_a_ready_lookahead_cancels_its_delivery_and_retry_preserves_the_cut() {
        cancel_ready(1)
    }

    #[test]
    fn paused_two_slot_drafts_are_not_consumed_or_committed_and_retry_still_works() {
        cancel_ready(2)
    }
    fn cancel_ready(windows: u8) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("test.wav");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=r=48000:d=65"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let command = root.path().join("podcast-speech");
        fs::write(
            &command,
            r#"#!/usr/bin/env python3
import sys, json, time
from pathlib import Path
root=Path(__file__).parent
fail=root/'fail'
for n,line in enumerate(sys.stdin,1):
    q=json.loads(line)
    if q['op']=='vad':
        (root/('vad'+str(n))).touch()
        res={'spans':[{'startMs':0,'endMs':7000},{'startMs':7500,'endMs':9000}]}
    elif q['op']=='transcribe':
        if fail.exists():
            fail.unlink()
            res={'error':'fixture'}
        else:
            if not (root/'first').exists():
                limit=time.monotonic()+6
                while not (root/'vad2').exists() and time.monotonic()<limit:time.sleep(.005)
                (root/'first').touch()
            off=q['ownedStartMs']
            res={'items':[dict(text='甲',startMs=off+300,endMs=off+500)]}
    else:
        res={'items':[dict(text=c,startMs=300,endMs=500) for c in q['units']]}
    print(json.dumps(res),flush=True)
"#,
        )
        .unwrap();
        fs::set_permissions(&command, fs::Permissions::from_mode(0o700)).unwrap();
        let mut trial = super::super::tests::trial();
        trial.deadline = Instant::now() + Duration::from_secs(30);
        trial.windows = windows;
        trial.route.runtime = root.path().to_owned();
        trial.prefetch = true;
        trial.pipeline = true;
        trial.timeline = Some(timeline::Trace::new());
        let trial = Arc::new(trial);
        let _scope = scope::enter(trial.clone(), false);
        let store = Store::create_empty(&root.path().join("pause.podedit")).unwrap();
        let asset = store.add_asset(&path, Some(0)).unwrap();
        let id = &asset.id;
        store.speech_enqueue(id, 0).unwrap();
        store
            .speech_run_measured(|event| {
                if matches!(event, SpeechEvent::TranscriptSaved { .. }) {
                    if windows == 2 {
                        let limit = Instant::now() + Duration::from_secs(5);
                        let t = trial.timeline.as_ref().unwrap();
                        while t.ready_count() < 3 && Instant::now() < limit {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        assert_eq!(t.ready_count(), 3);
                    }
                    store.speech_pause(id, 0).unwrap();
                }
            })
            .unwrap();
        assert!(root.path().join("vad2").exists());
        let live = || store.perf_counts(id, 0).unwrap();
        let words = || store.track_document(id, 0).unwrap().words;
        assert_eq!(words().len(), 1);
        assert_eq!(live()["running"], 0);
        assert!(live()["queued"].as_u64().unwrap() > 0);
        assert_eq!(trial.count.transcriptions.load(Ordering::Acquire), 1);
        let timing = || crate::speech::timing::snapshot(&root.path().join("pause.podedit"));
        assert_eq!(timing()["state"], "paused");
        store.speech_cancel(id, 0).unwrap();
        assert_eq!(timing()["state"], "finished");
        assert_eq!(live()["queued"], 0);
        assert_eq!(words().len(), 1);
        let fail = root.path().join("fail");
        fs::write(&fail, []).unwrap();
        store.speech_resume(id, 0).unwrap();
        store.speech_run().unwrap();
        assert!(!fail.exists());
        assert_eq!(live()["failed"], 1);
        assert_eq!(timing()["state"], "finished");
        let cuts = store.perf_cuts(id, 0).unwrap();
        store.speech_retry_failed(id, 0).unwrap();
        store.speech_run().unwrap();
        assert_eq!(live()["failed"], 0);
        assert_eq!(timing()["state"], "finished");
        assert_eq!(live()["running"], 0);
        assert_eq!(store.perf_cuts(id, 0).unwrap(), cuts);
        assert_eq!(words().len(), cuts.len());
    }
}
