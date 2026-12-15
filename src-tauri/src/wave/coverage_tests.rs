use super::*;
use std::fs::File;

// Coverage is about validated publication, not the sidecar payload contents.
// Sparse blocks exercise real directory enumeration without generating audio.
fn fixture(dir: &Path, blocks: u64) -> PlaybackPlan {
    let path = dir.join("synthetic");
    File::create(&path).unwrap();
    let cache_root = dir.join("pcm");
    std::fs::create_dir(&cache_root).unwrap();
    let asset = Asset {
        path,
        id: "synthetic".into(),
        alignment_status: crate::media::AlignmentStatus::Pending,
        aligned_streams: vec![],
        media: crate::media::MediaInfo {
            start_us: None,
            duration_us: Some(blocks as i64 * 4_000_000),
            primary_stream_index: 0,
            tracks: vec![],
        },
    };
    for stream in 0..3 {
        let key = pcm_cache::media_key(&asset, stream).unwrap();
        for i in 0..blocks {
            File::create(cache_root.join(format!("{key}-{}.f32le", i * 4 * RATE)))
                .unwrap()
                .set_len(4 * RATE * FRAME_BYTES)
                .unwrap();
        }
    }
    let range = Range {
        start: 0,
        end: blocks * 4 * RATE,
    };
    PlaybackPlan {
        cache_root,
        assets: vec![asset],
        revision: 17,
        range,
        parts: vec![(0, range, vec![0, 1, 2])],
    }
}

#[test]
fn mixed_coverage_rechecks_membership_and_lengths() {
    let root = tempfile::tempdir().unwrap();
    let mut plan = fixture(root.path(), 4);
    assert_eq!(cache_view(&plan).unwrap().ready, [plan.range]);
    let key = pcm_cache::media_key(&plan.assets[0], 1).unwrap();
    let block = plan.cache_root.join(format!("{key}-{}.f32le", 4 * RATE));
    File::create(&block).unwrap().set_len(47).unwrap();
    let hole = [
        Range {
            start: 0,
            end: 4 * RATE,
        },
        Range {
            start: 8 * RATE,
            end: 16 * RATE,
        },
    ];
    assert_eq!(cache_view(&plan).unwrap().ready, hole);
    std::fs::remove_file(&block).unwrap();
    assert_eq!(cache_view(&plan).unwrap().ready, hole);
    let noncanonical = plan.cache_root.join(format!("{key}-0{}.f32le", 4 * RATE));
    File::create(&noncanonical)
        .unwrap()
        .set_len(4 * RATE * FRAME_BYTES)
        .unwrap();
    assert_eq!(cache_view(&plan).unwrap().ready, hole);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&noncanonical, &block).unwrap();
        assert_eq!(cache_view(&plan).unwrap().ready, hole);
    }
    plan.parts[0].2 = vec![0, 2];
    assert_eq!(cache_view(&plan).unwrap().ready, [plan.range]);
    File::create(&plan.assets[0].path)
        .unwrap()
        .set_len(17)
        .unwrap();
    assert!(cache_view(&plan).unwrap().ready.is_empty());
}

#[test]
#[ignore = "Manual timing probe: 13,500 sparse files, use a sparse-capable temporary volume"]
fn benchmark_mixed_coverage() {
    let root = tempfile::tempdir().unwrap();
    let mut plan = fixture(root.path(), 4500);
    for streams in [1, 3] {
        plan.parts[0].2 = (0..streams).collect();
        let mut elapsed = vec![];
        for _ in 0..12 {
            let start = std::time::Instant::now();
            assert_eq!(cache_view(&plan).unwrap().ready, [plan.range]);
            elapsed.push(start.elapsed().as_micros());
        }
        eprintln!("streams={streams} coverage_us={elapsed:?}");
    }
}

#[test]
fn aliased_streams_preserve_clip_order_and_separate_duration_checks() {
    let root = tempfile::tempdir().unwrap();
    let mut plan = fixture(root.path(), 3);
    let mut shorter = plan.assets[0].clone();
    shorter.id = "another".into();
    shorter.media.duration_us = Some(10_000_000);
    plan.assets.push(shorter);
    plan.parts = vec![
        (
            0,
            Range {
                start: 8 * RATE,
                end: 12 * RATE,
            },
            vec![0],
        ),
        (
            1,
            Range {
                start: 4 * RATE,
                end: 10 * RATE,
            },
            vec![0],
        ),
        (
            0,
            Range {
                start: 2 * RATE,
                end: 4 * RATE,
            },
            vec![0],
        ),
    ];
    // A four-second terminal block is not valid for the shorter alias.
    assert_eq!(
        cache_view(&plan).unwrap().ready,
        [
            Range {
                start: 0,
                end: 8 * RATE
            },
            Range {
                start: 10 * RATE,
                end: 12 * RATE
            }
        ]
    );
}
