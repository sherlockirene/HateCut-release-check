use super::*;
use crate::pcm_cache::{FRAME_BYTES, Jump, PlaybackPressure};
use std::{process::Command, thread};
#[derive(Clone, Copy)]
enum Probe {
    InsideColdBatch,
    OutsideColdBatch,
    AlreadyUrgent,
    Budget,
    Replaced,
    FocusChange,
    Pause,
    Cancelled,
    Sequential,
}
fn run(probe: Probe) {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("indexed.wav");
    let rate = if matches!(probe, Probe::Sequential) {
        44100
    } else {
        48000
    };
    assert!(
        Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("sine=r={rate}:d=39")
            ])
            .arg(&input)
            .status()
            .unwrap()
            .success()
    );
    let store = Store::create_empty(&tmp.path().join("speech.podedit")).unwrap();
    let asset = store.add_asset(&input, Some(0)).unwrap();
    let db = store.connect(false).unwrap();
    initialize(&db).unwrap();
    let current = Chunk {
        id: 1,
        asset: asset.id.clone(),
        stream: 0,
        start: 0,
        end: 20_000_000,
        source: source_key(&asset).unwrap(),
        cues: Cues(vec![]),
    };
    db.execute(
        "INSERT INTO speech_chunks(id,asset,stream,start_us,end_us,source,cues,status)
        VALUES (1,?1,0,0,20000000,?2,'[]','running'),(2,?1,0,20000000,39000000,?2,'[]','queued')",
        params![asset.id, current.source],
    )
    .unwrap();
    db.execute("INSERT INTO speech_asr_windows VALUES (2,2)", [])
        .unwrap();
    let cache = crate::pcm_cache::directory(&store.0);
    let mut trial = crate::perf::tests::trial();
    trial.pipeline = true;
    trial.prefetch = true;
    trial.deadline = Instant::now() + Duration::from_secs(15);
    let trial = Arc::new(trial);
    let _scope = scope::enter(trial.clone(), false);
    let profiles = Profiles::load().unwrap();
    let mut pipe = Pipeline::default();
    let starts = || trial.count.launches.load(Ordering::Acquire);
    let at_entry = matches!(
        probe,
        Probe::AlreadyUrgent
            | Probe::FocusChange
            | Probe::Pause
            | Probe::Cancelled
            | Probe::Budget
            | Probe::Replaced
    );
    let before = at_entry.then(|| PlaybackPressure::preparing(&cache));
    if matches!(probe, Probe::Budget) {
        store.speech_playback_busy(true).unwrap();
        assert!(read_ahead::next(&db, &current).unwrap().is_none());
    }
    pipe.prepare(&store, &db, &asset, &current, &profiles, &mut None);
    if matches!(probe, Probe::Sequential) {
        assert!(pipe.next.is_none());
        assert_eq!(starts(), 0);
        return;
    }
    let next = pipe
        .next
        .take()
        .expect("brief playback pressure must preserve one required input");
    let limit = Instant::now() + Duration::from_secs(5);
    let inside = matches!(probe, Probe::InsideColdBatch);
    if at_entry {
        match probe {
            Probe::FocusChange => store.speech_focus(&asset.id, 0, 33_000_000).unwrap(),
            Probe::Pause => store.speech_pause(&asset.id, 0).unwrap(),
            Probe::Cancelled => store.speech_cancel(&asset.id, 0).unwrap(),
            Probe::Replaced => {
                db.execute("INSERT INTO speech_generation VALUES(1,1)", [])
                    .unwrap();
            }
            _ => {}
        }
        assert_eq!(starts(), 0);
        drop(before);
        if !matches!(probe, Probe::AlreadyUrgent | Probe::Budget) {
            assert!(next.task.take().is_err());
            assert_eq!(starts(), 0);
            return;
        }
    } else {
        // C owns its cold FFmpeg batch. Interleave a genuine 50-ms
        // playback read, on that same block or a disjoint one.
        while starts() == 0 && Instant::now() < limit {
            thread::yield_now()
        }
        assert_eq!(starts(), 1);
        let pressure = PlaybackPressure::preparing(&cache);
        let start = wave::RATE * if inside { 21 } else { 2 };
        let mut output = vec![0u8; (wave::RATE * FRAME_BYTES / 20) as usize];
        StreamingPcm::new(&cache, &asset, 0)
            .unwrap()
            .read_jump(
                &mut Jump::default(),
                start,
                &mut output,
                || Instant::now() > limit,
                |_| {},
            )
            .unwrap();
        assert!(output.iter().any(|&x| x != 0));
        drop(pressure);
    }
    // Do not call advance() or stamp current as done. The held ASR cannot
    // be the trigger to recompute a window after the jump.
    let prepared = next
        .task
        .take()
        .expect("next input was discarded on playback instead of resuming")
        .0;
    assert_eq!(prepared.cut, 20_000_000..39_000_000);
    if matches!(probe, Probe::Budget) {
        assert!(
            read_ahead::next(&db, &current).unwrap().is_none(),
            "input must not require a model dispatch or spend the lease"
        );
        store.speech_playback_busy(false).unwrap();
        assert_eq!(
            read_ahead::next(&db, &current).unwrap().unwrap(),
            next.demand
        );
    }
    assert_eq!(prepared.window, 18_500_000..39_000_000);
    assert_eq!(starts(), if inside || at_entry { 1 } else { 2 });
    let reference = speech_audio(&cache, &asset, 0, prepared.window, || false).unwrap();
    assert!(
        std::fs::read(reference.path()).unwrap() == std::fs::read(prepared.audio.path()).unwrap()
    );
    assert_eq!(starts(), if inside || at_entry { 1 } else { 2 });
}
#[test]
fn same_cold_batch_keeps_other_consumers() {
    run(Probe::InsideColdBatch)
}
#[test]
fn cold_jump_does_not_discard_inflight_input() {
    run(Probe::OutsideColdBatch)
}
#[test]
fn no_work_is_lost_when_pressure_precedes_preparation() {
    run(Probe::AlreadyUrgent)
}
#[test]
fn resumed_input_rechecks_focus_pause_and_cancel() {
    for case in [
        Probe::FocusChange,
        Probe::Pause,
        Probe::Cancelled,
        Probe::Replaced,
    ] {
        run(case)
    }
}
#[test]
fn desktop_lease_holds_dispatch_without_losing_the_input() {
    run(Probe::Budget)
}
#[test]
fn sequential_source_uses_existing_fallback() {
    run(Probe::Sequential)
}
