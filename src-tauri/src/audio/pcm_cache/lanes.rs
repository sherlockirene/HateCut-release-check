//! Real child-process counts. Synchronise at decoder and consumer boundaries,
//! never on sub-millisecond timing assertions or a sound device.
use super::*;
use crate::perf::scope;
use std::cell::Cell;
use std::sync::{Arc, atomic::Ordering, mpsc};
use std::time::Instant;

fn fixture(root: &Path) -> Asset {
    let path = root.join("tracks.mka");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=450:sample_rate=48000:duration=23",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=938:sample_rate=48000:duration=23",
                "-map",
                "0:a",
                "-map",
                "1:a",
                "-c:a",
                "aac"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    Asset {
        id: "fixture".into(),
        media: crate::media::probe(&path).unwrap(),
        path,
        alignment_status: crate::media::AlignmentStatus::Pending,
        aligned_streams: vec![],
    }
}

fn trial() -> Arc<scope::Trial> {
    Arc::new(crate::perf::tests::trial())
}

fn launches(t: &scope::Trial) -> usize {
    t.count.launches.load(Ordering::Acquire)
}

fn reader_pair(batch: bool, other: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let asset = fixture(root);
    let t = trial();
    let _foreground = scope::enter(t.clone(), false);
    let mut first = StreamingPcm::new(root, &asset, 0).unwrap();
    assert!(first.is_indexed());
    let pos = (if other {
        16
    } else if batch {
        4
    } else {
        0
    }) * RATE
        + 1;
    let mut got = vec![0; 4096 * FRAME_BYTES as usize];
    let limit = Instant::now() + Duration::from_secs(10);
    thread::scope(|threads| {
        let (go, wait) = mpsc::channel();
        let (joined, proceed) = mpsc::channel();
        let output = &mut got;
        let t2 = t.clone();
        let asset = &asset;
        let observer = threads.spawn(move || {
            let _scope = scope::enter(t2.clone(), false);
            let mut other_reader = StreamingPcm::new(root, asset, 0).unwrap();
            wait.recv_timeout(Duration::from_secs(6)).unwrap();
            if batch {
                other_reader
                    .read(
                        pos,
                        output,
                        || Instant::now() > limit,
                        |state| {
                            if state.is_some() && !other {
                                let _ = joined.send(());
                            }
                        },
                    )
                    .unwrap();
            } else {
                let calls = Cell::new(0);
                other_reader
                    .read_speech(pos, output, || {
                        calls.set(calls.get() + 1);
                        // The cold single-block wait loop, after registering demand.
                        if calls.get() == 2 {
                            let _ = joined.send(());
                        }
                        Instant::now() > limit
                    })
                    .unwrap();
            }
            if other {
                joined.send(()).unwrap();
            }
        });
        let sent = Cell::new(false);
        let stop = || {
            if !sent.get() && launches(&t) > 0 {
                sent.set(true);
                go.send(()).unwrap();
                // The different-block seek must be able to finish while this
                // entire speech batch is still held, without an audio device.
                proceed.recv_timeout(Duration::from_secs(6)).unwrap();
            }
            (!other && sent.get()) || Instant::now() > limit
        };
        let result = if batch {
            first.read_speech(0, &mut vec![0; (12 * RATE * FRAME_BYTES) as usize], stop)
        } else {
            first.read(0, &mut vec![0; 4096], stop, |_| {})
        };
        assert!(sent.get());
        if other {
            result.unwrap()
        } else {
            assert_eq!(result.unwrap_err().code, "PLAYBACK_STOPPED");
        }
        observer.join().unwrap();
    });
    assert!(got.iter().any(|v| *v != 0));
    let mut replay = vec![0; got.len()];
    StreamingPcm::new(root, &asset, 0)
        .unwrap()
        .read(pos, &mut replay, || false, |_| {})
        .unwrap();
    assert!(replay == got);
    assert_eq!(
        launches(&t),
        if other { 2 } else { 1 },
        "joining and warm replay must not relaunch"
    );
    let mut second = StreamingPcm::new(root, &asset, 1).unwrap();
    second.read(pos, &mut replay, || false, |_| {}).unwrap();
    assert!(replay != got);
    assert_eq!(launches(&t), if other { 3 } else { 2 });
    assert!(
        root.read_dir()
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().starts_with("decode-"))
    );
}

#[test]
fn cancelled_playback_leaves_same_block_decoder_for_speech() {
    reader_pair(false, false);
}
#[test]
fn cancelled_speech_batch_keeps_the_requested_playback_block() {
    reader_pair(true, false);
}
#[test]
fn independent_jump_completes_before_a_held_speech_batch() {
    reader_pair(true, true);
}

// Exercise the very same handoff slot and read_jump entry point as Transport.
// The first requested frames change, but the aligned source block does not.
#[test]
fn repeated_generations_in_one_block_transfer_one_writer_and_release_on_stop() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let asset = fixture(root);
    let t = trial();
    let _scope = scope::enter(t.clone(), false);
    let mut handoff = Jump::default();
    let initial = StreamingPcm::new(root, &asset, 0).unwrap();
    let part = initial.block_range(0);
    let path = initial.block_path(part, "f32le");
    drop(initial);
    let mut buf = vec![0; 4096];
    for n in 0..4 {
        let mut reader = StreamingPcm::new(root, &asset, 0).unwrap();
        let polls = Cell::new(0);
        let stop = || {
            polls.set(polls.get() + 1);
            launches(&t) > 0 && polls.get() >= 2
        };
        let e = reader
            .read_jump(&mut handoff, n * 100 + 1, &mut buf, stop, |_| {})
            .unwrap_err();
        assert_eq!(e.code, "PLAYBACK_STOPPED");
        drop(reader);
        assert_eq!(launches(&t), 1);
        assert!(!path.exists());
        assert!(flight::Flight::waiting(path.clone(), part));
        assert_eq!(clear(root).unwrap_err().code, "PCM_CACHE_BUSY");
    }
    let mut jump = StreamingPcm::new(root, &asset, 0).unwrap();
    jump.read_jump(&mut handoff, RATE + 1, &mut buf, || false, |_| {})
        .unwrap();
    drop(jump);
    assert_eq!(launches(&t), 1);
    assert!(!flight::Flight::waiting(path.clone(), part));
    assert_eq!(ready_ranges(root, &asset, 0).unwrap(), vec![part]);
    let mut exact = vec![0; buf.len()];
    StreamingPcm::new(root, &asset, 0)
        .unwrap()
        .read_speech(RATE + 1, &mut exact, || false)
        .unwrap();
    assert!(exact == buf);
    assert_eq!(launches(&t), 1);
    let mut stale = StreamingPcm::new(root, &asset, 0).unwrap();
    let stale_part = stale.block_range(9 * RATE);
    let stale_path = stale.block_path(stale_part, "f32le");
    stale
        .read_jump(
            &mut handoff,
            9 * RATE,
            &mut buf,
            || launches(&t) >= 2,
            |_| {},
        )
        .unwrap_err();
    drop(stale);
    assert!(flight::Flight::waiting(stale_path.clone(), stale_part));
    handoff.clear();
    assert!(!flight::Flight::waiting(stale_path.clone(), stale_part));
    assert!(!stale_path.exists());
    clear(root).unwrap();
}

#[test]
fn a_different_jump_or_revision_never_relabels_an_interrupted_writer() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let asset = fixture(root);
    let t = trial();
    let _scope = scope::enter(t.clone(), false);
    let mut handoff = Jump::default();
    let mut buf = vec![0; 4096];
    for (nth, start) in [(1, 0), (2, 8 * RATE)] {
        let mut old = StreamingPcm::new(root, &asset, 0).unwrap();
        let error = old
            .read_jump(
                &mut handoff,
                start,
                &mut buf,
                || launches(&t) >= nth,
                |_| {},
            )
            .unwrap_err();
        assert_eq!(error.code, "PLAYBACK_STOPPED");
        assert_eq!(launches(&t), nth);
    }
    let initial = StreamingPcm::new(root, &asset, 0).unwrap();
    let stale = initial.block_path(initial.block_range(8 * RATE), "f32le");
    drop(initial);
    File::options()
        .write(true)
        .open(&asset.path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    let mut replacement = StreamingPcm::new(root, &asset, 0).unwrap();
    replacement
        .read_jump(&mut handoff, 8 * RATE + 1, &mut buf, || false, |_| {})
        .unwrap();
    assert_eq!(launches(&t), 3);
    assert!(buf.iter().any(|b| *b != 0));
    assert!(!stale.exists());
    assert_eq!(
        ready_ranges(root, &asset, 0).unwrap(),
        vec![replacement.block_range(8 * RATE)]
    );
    drop(replacement);
    clear(root).unwrap();
}

// Same production read entry points, no sound device; use only an explicitly
// supplied local indexed fixture. No source path or audio in the diagnostics.
#[test]
#[ignore = "manual source PCM lane probe: PODCAST_PCM_TEST_INPUT, indexed stream 0, 3+ minutes"]
fn indexed_jump_latency_under_speech_preparation() {
    let path =
        PathBuf::from(std::env::var_os("PODCAST_PCM_TEST_INPUT").expect("supply a local fixture"));
    assert!(path.is_file() && path.is_absolute());
    let asset = Asset {
        id: "test".into(),
        media: crate::media::probe(&path).unwrap(),
        path,
        alignment_status: crate::media::AlignmentStatus::Pending,
        aligned_streams: vec![],
    };
    for same in [true, false] {
        for _ in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let t = trial();
            let _scope = scope::enter(t.clone(), false);
            let mut player = StreamingPcm::new(root, &asset, 0).unwrap();
            assert!(player.is_indexed() && player.source_end > 175 * RATE);
            let pos = (if same { 32 } else { 168 }) * RATE + 1;
            let mut got = vec![0; 4096 * FRAME_BYTES as usize];
            let mut jump = Jump::default();
            let limit = Instant::now() + Duration::from_secs(10);
            let mut first = None;
            let began = Instant::now();
            thread::scope(|scope| {
                let t2 = t.clone();
                let other_asset = &asset;
                let prep = scope.spawn(move || {
                    let _s = scope::enter(t2, true);
                    let reader = StreamingPcm::preview_next(root, other_asset, 0).unwrap();
                    reader
                        .warm_speech(28 * RATE, 48 * RATE, || Instant::now() >= limit)
                        .unwrap();
                    began.elapsed()
                });
                while launches(&t) == 0 {
                    assert!(Instant::now() < limit);
                    thread::sleep(Duration::from_millis(1));
                }
                let _pressure = PlaybackPressure::preparing(root);
                let at = Instant::now();
                player
                    .read_jump(&mut jump, pos, &mut got, || Instant::now() >= limit, |_| {})
                    .unwrap();
                first = Some((at.elapsed(), began.elapsed(), prep.join().unwrap()));
            });
            let (cold, when, speech) = first.unwrap();
            let mut warm = vec![0; got.len()];
            let mut replay = StreamingPcm::new(root, &asset, 0).unwrap();
            let at = Instant::now();
            replay
                .read_jump(
                    &mut jump,
                    pos,
                    &mut warm,
                    || Instant::now() >= limit,
                    |_| {},
                )
                .unwrap();
            let hot = at.elapsed();
            assert!(warm == got);
            assert_eq!(launches(&t), if same { 1 } else { 2 });
            assert_eq!(t.count.warmed.load(Ordering::Relaxed), 5);
            let reference = tempfile::tempdir().unwrap();
            StreamingPcm::new(reference.path(), &asset, 0)
                .unwrap()
                .read_speech(pos, &mut warm, || false)
                .unwrap();
            assert!(warm == got);
            eprintln!(
                "same={same} cold_us={} hot_us={} earlier={} speech_us={}",
                cold.as_micros(),
                hot.as_micros(),
                when < speech,
                speech.as_micros()
            );
        }
    }
}
