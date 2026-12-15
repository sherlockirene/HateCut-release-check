use super::super::{AlignmentStatus, speech_audio};
use super::*;
use std::{
    fs::{self, File, OpenOptions},
    process::Command,
    time::{Duration, Instant, SystemTime},
};

fn fixture(dir: &Path, indexed: bool) -> Asset {
    let path = dir.join(if indexed { "tone.wav" } else { "tracks.m4a" });
    let mut encoder = Command::new("ffmpeg");
    encoder.args([
        "-nostdin",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=443:sample_rate=48000:duration=60",
    ]);
    if indexed {
        encoder.args(["-t", "8", "-c:a", "pcm_s16le"]);
    } else {
        encoder.args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=991:sample_rate=48000:duration=60",
            "-map",
            "0:a",
            "-map",
            "1:a",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
        ]);
    }
    assert!(encoder.arg(&path).status().unwrap().success());
    Asset {
        id: "synthetic".into(),
        media: crate::media::probe(&path).unwrap(),
        path,
        alignment_status: AlignmentStatus::Pending,
        aligned_streams: vec![],
    }
}

#[test]
fn exact_subrange_preserves_phase_and_does_not_keep_a_reader() {
    let _job = scope();
    let dir = tempfile::tempdir().unwrap();
    let asset = fixture(dir.path(), false);
    let cache = dir.path().join("cache");
    let parent = read(&cache, &asset, 0, 48_000, 96_000, || false).unwrap();
    let part = read(&cache, &asset, 0, 48_001, 48_000, || false).unwrap();
    assert!(Rc::ptr_eq(&part.data, &parent.data));
    assert!(part.bytes() == &parent.bytes()[FRAME..48_001 * FRAME]);
    let wav = |root: &Path| {
        let file = speech_audio(root, &asset, 0, 1_000_021..2_000_021, || false).unwrap();
        fs::read(file.path()).unwrap()
    };
    let hit = wav(&cache);
    assert_eq!(hit.len(), 32_044);
    assert!(hit == wav(&dir.path().join("uncached")));
    // Neither the shared project guard nor the exclusive writer survives a read.
    let key = RECENT.with_borrow(|windows| windows.back().unwrap().revision.clone());
    for path in [cache.join("guard"), cache.join(format!("{key}.lock"))] {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        lock.try_lock().unwrap();
    }
    let mut other = StreamingPcm::new(&cache, &asset, 0).unwrap();
    let mut independent = vec![0; part.bytes().len()];
    let started = Instant::now();
    other
        .read(
            48_001,
            &mut independent,
            || started.elapsed() > Duration::from_secs(5),
            |_| {},
        )
        .unwrap();
    assert!(part.bytes() == independent);
}

#[test]
fn no_reuse_across_range_misses_tracks_assets_or_revisions() {
    let _job = scope();
    let dir = tempfile::tempdir().unwrap();
    let asset = fixture(dir.path(), false);
    let cache = dir.path().join("cache");
    let take = |asset: &Asset, stream, frame, len| {
        read(&cache, asset, stream, frame, len, || false).unwrap()
    };
    let first = take(&asset, 0, 48_000, 96_000);
    let other_track = take(&asset, 1, 48_000, 96_000);
    assert!(first.bytes() != other_track.bytes());
    let other_asset = Asset {
        id: "other".into(),
        ..asset.clone()
    };
    assert!(!Rc::ptr_eq(
        &first.data,
        &take(&other_asset, 0, 48_000, 96_000).data
    ));
    assert!(Rc::ptr_eq(
        &first.data,
        &take(&asset, 0, 48_000, 96_000).data
    ));
    File::options()
        .write(true)
        .open(&asset.path)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(2))
        .unwrap();
    let changed = take(&asset, 0, 48_000, 96_000);
    assert!(!Rc::ptr_eq(&first.data, &changed.data));
    assert!(first.bytes() == changed.bytes());
    for (frame, len) in [(47_999, 96_000), (48_000, 96_001), (150_000, 960)] {
        let miss = take(&asset, 0, frame, len);
        assert!(!Rc::ptr_eq(&changed.data, &miss.data));
        assert_eq!(miss.bytes().len(), len * FRAME);
    }
}

#[test]
fn cancelled_hits_and_short_disk_reads_do_not_bypass_errors() {
    let _job = scope();
    let dir = tempfile::tempdir().unwrap();
    let asset = fixture(dir.path(), false);
    let cache = dir.path().join("cache");
    let attempt = |cancelled| read(&cache, &asset, 0, 0, 48_000, move || cancelled);
    assert_eq!(attempt(true).err().unwrap().code, "PLAYBACK_STOPPED");
    assert!(RECENT.with_borrow(VecDeque::is_empty));
    let _first = attempt(false).unwrap();
    assert_eq!(attempt(true).err().unwrap().code, "PLAYBACK_STOPPED");
    // A valid on-disk block wins over memory. Truncating it after open must
    // surface read_exact's error, not return stale or padded bytes.
    let key = RECENT.with_borrow(|windows| windows[0].revision.clone());
    let file = File::create(cache.join(format!("{key}.f32le"))).unwrap();
    file.set_len(96_000 * FRAME_BYTES).unwrap();
    let result = read(&cache, &asset, 0, 0, 48_000, || {
        file.set_len(0).unwrap();
        false
    });
    assert_eq!(result.err().unwrap().code, "PCM_CACHE_IO");
    assert_eq!(RECENT.with_borrow(VecDeque::len), 1);
    clear();
    assert!(RECENT.with_borrow(VecDeque::is_empty));
}

#[test]
fn indexed_blocks_already_have_a_cache() {
    let _job = scope();
    let dir = tempfile::tempdir().unwrap();
    let asset = fixture(dir.path(), true);
    let cache = dir.path().join("cache");
    assert!(StreamingPcm::new(&cache, &asset, 0).unwrap().is_indexed());
    let take = || read(&cache, &asset, 0, 48_001, 48_000, || false).unwrap();
    assert!(take().bytes() == take().bytes());
    assert!(RECENT.with_borrow(VecDeque::is_empty));
}

#[test]
fn capacity_is_bounded_across_assets_and_scopes() {
    let job = scope();
    let add = |id: usize, bytes| {
        let mut data = Vec::with_capacity(bytes);
        data.resize(FRAME, 0);
        remember(Window {
            root: "one".into(),
            asset: id.to_string(),
            revision: "rev".into(),
            start: 100,
            pcm: Rc::new(data),
        });
    };
    for i in 0..10 {
        add(i, FRAME);
    }
    RECENT.with_borrow(|windows| {
        assert_eq!(windows.len(), MAX_WINDOWS);
        assert_eq!(windows[0].asset, "9");
        assert!(
            windows[0]
                .covered(Path::new("two"), "9", "rev", 100, FRAME)
                .is_none()
        );
        assert!(
            windows[0]
                .covered(Path::new("one"), "9", "rev", u64::MAX, FRAME)
                .is_none()
        );
    });
    add(10, MAX_BYTES / 2 + 1);
    add(11, MAX_BYTES / 2 + 1);
    add(12, MAX_BYTES + 1);
    RECENT.with_borrow(|windows| {
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].asset, "11");
    });
    drop(job);
    assert!(RECENT.with_borrow(VecDeque::is_empty));
}

#[test]
fn source_change_while_decoder_owns_the_lock_cannot_seed_a_window() {
    use std::cell::Cell;
    let _job = scope();
    let dir = tempfile::tempdir().unwrap();
    let asset = fixture(dir.path(), false);
    let cache = dir.path().join("cache");
    let key = StreamingPcm::new(&cache, &asset, 0)
        .unwrap()
        .sequential_revision(48_000)
        .unwrap()
        .to_owned();
    let writer = cache.join(format!("{key}.lock"));
    let changed = Cell::new(false);
    let bump = |seconds| {
        File::options()
            .write(true)
            .open(&asset.path)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(seconds))
            .unwrap()
    };
    let during = read(&cache, &asset, 0, 0, 48_000, || {
        if !changed.get() && writer.is_file() {
            let lock = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&writer)
                .unwrap();
            assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
            bump(2);
            changed.set(true);
        }
        false
    });
    assert!(changed.get());
    assert_eq!(during.err().unwrap().code, "PCM_SOURCE_CHANGED");
    assert!(RECENT.with_borrow(VecDeque::is_empty));
    let _new = read(&cache, &asset, 0, 0, 48_000, || false).unwrap();
    assert_ne!(
        RECENT.with_borrow(|windows| windows[0].revision.clone()),
        key
    );
    // A hit must also recheck if the source changes while checking for cancellation.
    let hit = read(&cache, &asset, 0, 0, 48_000, || {
        bump(5);
        false
    });
    assert_eq!(hit.err().unwrap().code, "PCM_SOURCE_CHANGED");
}
