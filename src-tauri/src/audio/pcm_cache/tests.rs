use super::*;

#[test]
fn aac_lc_seek_matches_the_sequential_sample_lattice() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("late-aac.mkv");
    crate::media::ffmpeg::run(
        "ffmpeg",
        &[
            OsStr::new("-v"),
            OsStr::new("error"),
            OsStr::new("-f"),
            OsStr::new("lavfi"),
            OsStr::new("-i"),
            OsStr::new("anoisesrc=r=48000:d=15:s=48"),
            OsStr::new("-c:a"),
            OsStr::new("aac"),
            OsStr::new("-output_ts_offset"),
            OsStr::new("2"),
            source.as_os_str(),
        ],
    )
    .unwrap();
    let asset = Asset {
        media: crate::media::probe(&source).unwrap(),
        path: source,
        id: "aac".into(),
        alignment_status: crate::media::AlignmentStatus::Pending,
        aligned_streams: vec![],
    };
    let (mut sequential, _) = open(
        &dir.path().join("full"),
        &asset,
        0,
        source_frames(&asset).unwrap(),
    )
    .unwrap();
    let scratch = dir.path().join("sparse");
    let mut reader = StreamingPcm::new(&scratch, &asset, 0).unwrap();
    assert!(reader.is_indexed());
    let mut block = [0; 512 * FRAME_BYTES as usize];
    let mut expected = block;
    for start in [9 * RATE + 123, 13 * RATE + 225] {
        read_bytes(&mut sequential.file, start, &mut expected).unwrap();
        reader.read(start, &mut block, || false, |_| {}).unwrap();
        assert_eq!(block, expected);
    }
    assert_eq!(
        ready_ranges(&scratch, &asset, 0).unwrap()[0].start,
        8 * RATE
    );
}

#[test]
fn cold_late_mkv_read_matches_sequential_without_creating_a_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("late.mkv");
    crate::media::ffmpeg::run("ffmpeg", &[
        OsStr::new("-v"), OsStr::new("error"), OsStr::new("-f"), OsStr::new("lavfi"),
        OsStr::new("-i"), OsStr::new("sine=frequency=451:sample_rate=48000:duration=14"),
        OsStr::new("-itsoffset"), OsStr::new("0.07"), OsStr::new("-f"), OsStr::new("lavfi"),
        OsStr::new("-i"),
        OsStr::new("sine=frequency=753:sample_rate=48000:duration=13.93,asetnsamples=n=480,aselect=not(between(t\\,9\\,9.2))"),
        OsStr::new("-map"), OsStr::new("0:a"), OsStr::new("-map"), OsStr::new("1:a"),
        OsStr::new("-c:a"), OsStr::new("flac"), OsStr::new("-frame_size"), OsStr::new("480"),
        OsStr::new("-output_ts_offset"), OsStr::new("2"), source.as_os_str(),
    ]).unwrap();
    let asset = Asset {
        media: crate::media::probe(&source).unwrap(),
        path: source,
        id: "asset".into(),
        alignment_status: crate::media::AlignmentStatus::Pending,
        aligned_streams: vec![],
    };
    let cold = dir.path().join("cold");
    let prepared = dir.path().join("prepared");
    let start = RATE * 10 + 123;
    let mut expected = [0; 4096 * FRAME_BYTES as usize];
    let mut actual = expected;
    {
        let mut reader = StreamingPcm::new(&cold, &asset, 1).unwrap();
        reader.read(start, &mut actual, || false, |_| {}).unwrap();
    }
    let size: u64 = cold
        .read_dir()
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.unwrap();
            (entry.path().extension().is_some_and(|ext| ext == "f32le"))
                .then(|| entry.metadata().unwrap().len())
        })
        .sum();
    assert!(size > 0 && size <= 8 * RATE * FRAME_BYTES, "{size}");
    let (mut reference, _) = open(&prepared, &asset, 1, source_frames(&asset).unwrap()).unwrap();
    read_bytes(&mut reference.file, start, &mut expected).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn streaming_cold_reads_match_prepared_pcm_and_stop_is_cancellable() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.wav");
    crate::media::ffmpeg::run(
        "ffmpeg",
        &[
            OsStr::new("-v"),
            OsStr::new("error"),
            OsStr::new("-f"),
            OsStr::new("lavfi"),
            OsStr::new("-i"),
            OsStr::new("sine=frequency=440:sample_rate=44100:duration=0.5"),
            source.as_os_str(),
        ],
    )
    .unwrap();
    let asset = Asset {
        media: crate::media::probe(&source).unwrap(),
        path: source,
        id: "asset".into(),
        alignment_status: crate::media::AlignmentStatus::Pending,
        aligned_streams: vec![],
    };
    let expected = root.path().join("prepared");
    let (mut prepared, _) = open(&expected, &asset, 0, source_frames(&asset).unwrap()).unwrap();
    let actual = root.path().join("streaming");
    let mut streaming = StreamingPcm::new(&actual, &asset, 0).unwrap();
    let mut seen = [0; 64 * FRAME_BYTES as usize];
    let mut reference = seen;
    for start in [0, 12_345, 23_936] {
        read_bytes(&mut prepared.file, start, &mut reference).unwrap();
        streaming.read(start, &mut seen, || false, |_| {}).unwrap();
        assert_eq!(seen, reference);
    }
    assert_eq!(
        streaming
            .read(0, &mut seen, || true, |_| {})
            .unwrap_err()
            .code,
        "PLAYBACK_STOPPED"
    );
}

#[test]
fn cache_clear_refuses_active_readers_and_preserves_unrelated_files() {
    let root = tempfile::tempdir().unwrap();
    let guard = lock_file(&root.path().join("guard")).unwrap();
    let pcm = root.path().join(format!("{}.f32le", "a".repeat(64)));
    let unrelated = root.path().join("notes.txt");
    std::fs::write(&pcm, b"1234").unwrap();
    std::fs::write(&unrelated, b"notes").unwrap();

    guard.lock_shared().unwrap();
    assert_eq!(clear(root.path()).unwrap_err().code, "PCM_CACHE_BUSY");
    assert!(pcm.is_file());
    guard.unlock().unwrap();
    drop(guard);

    assert_eq!(clear(root.path()).unwrap(), 4);
    assert!(!pcm.exists());
    assert!(unrelated.is_file());
}

#[test]
fn pcm_cache_reclaim_keeps_newest_and_published_blocks_but_leaves_other_files() {
    let dir = tempfile::tempdir().unwrap();
    let name = "c".repeat(64);
    let write = |path: &Path, seconds| {
        let file = File::create(path).unwrap();
        file.set_len(4).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    };
    let published = dir.path().join(format!("{name}-0.f32le"));
    let oldest = dir.path().join(format!("{name}-1.f32le"));
    let middle = dir.path().join(format!("{name}-2.f32le"));
    let newest = dir.path().join(format!("{name}-3.f32le"));
    let prefix = dir.path().join(format!("{name}.f32le"));
    let unknown = dir.path().join("not-a-pcm-key-0.f32le");
    for (index, path) in [&prefix, &unknown, &published, &oldest, &middle, &newest]
        .into_iter()
        .enumerate()
    {
        write(path, 100 + index as u64);
    }
    reclaim_blocks(dir.path(), 8, &published).unwrap();
    assert!(published.is_file() && newest.is_file());
    assert!(!oldest.exists() && !middle.exists());
    assert!(prefix.is_file() && unknown.is_file());
    // The budget is soft for the block we just published.
    reclaim_blocks(dir.path(), 0, &published).unwrap();
    assert!(published.is_file() && !newest.exists());
    assert_eq!(size(dir.path()).unwrap(), 8); // published block + complete prefix
}

#[test]
fn pcm_cache_prefix_requires_whole_frames_complete_blocks_or_exact_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefix.f32le");
    let total = CACHE_BLOCK_FRAMES + 7;
    assert!(cached_prefix(&path, 1, total).unwrap().is_none());
    let file = File::create(&path).unwrap();
    for (bytes, min, valid) in [
        (CACHE_BLOCK_FRAMES * FRAME_BYTES + 1, 1, None),
        ((CACHE_BLOCK_FRAMES - 1) * FRAME_BYTES, 1, None),
        (
            CACHE_BLOCK_FRAMES * FRAME_BYTES,
            1,
            Some(CACHE_BLOCK_FRAMES),
        ),
        (
            CACHE_BLOCK_FRAMES * FRAME_BYTES,
            CACHE_BLOCK_FRAMES + 1,
            None,
        ),
        (total * FRAME_BYTES, total, Some(total)),
        ((total + 1) * FRAME_BYTES, 1, None),
    ] {
        file.set_len(bytes).unwrap();
        assert_eq!(
            cached_prefix(&path, min, total)
                .unwrap()
                .map(|(_, frames)| frames),
            valid
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn pcm_cache_open_does_not_follow_a_cache_or_lock_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("unrelated");
    std::fs::write(&target, b"do not read or modify").unwrap();
    let link = dir.path().join("shortcut");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(cache_file(&link).unwrap_err().code, "PCM_CACHE_IO");
    assert_eq!(lock_file(&link).unwrap_err().code, "PCM_CACHE_IO");
    assert_eq!(std::fs::read(&target).unwrap(), b"do not read or modify");
}
