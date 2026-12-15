use super::*;

#[test]
#[ignore = "synthetic contention with a simulated 5ms callback, no CoreAudio device"]
fn pcm_supply_during_wave_and_speech() {
    use crate::{
        media::{self, AlignmentStatus, Asset},
        pcm_cache::{FRAME_BYTES, waveform},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("signal.mka");
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=550:sample_rate=48000:duration=46",
                "-c:a",
                "aac"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let asset = Asset {
        id: "a".into(),
        media: media::probe(&path).unwrap(),
        path,
        alignment_status: AlignmentStatus::Pending,
        aligned_streams: vec![],
    };
    let root = dir.path().join("cache");
    let mut reference = vec![];
    for cold in [true, false] {
        let mut play = StreamingPcm::new(&root, &asset, 0).unwrap();
        let mut speech = StreamingPcm::new(&root, &asset, 0).unwrap();
        assert!(play.is_indexed());
        let counters = Counters::default();
        let (mut tx, mut rx) = RingBuffer::new((RATE / 4) as usize);
        let mut captured = vec![];
        let pressure = PlaybackPressure::preparing(&root);
        let begun = Instant::now();
        let limit = begun + Duration::from_secs(15);
        let mut first = None;
        let mut tick = Duration::ZERO;
        let frames = RATE * 2;
        thread::scope(|scope| {
            scope.spawn(|| waveform(&root, &asset, 0).unwrap());
            scope.spawn(|| {
                speech
                    .read_speech(
                        12 * RATE,
                        &mut vec![0; (22 * RATE * FRAME_BYTES) as usize],
                        || Instant::now() > limit,
                    )
                    .unwrap()
            });
            let mut sent = 0;
            // A cut 0.5s before a block boundary exercises the real next-block producer.
            while sent < frames {
                let count = (frames - sent).min(4096);
                let mut pcm = vec![0; (FRAME_BYTES * count) as usize];
                play.read(
                    7 * RATE / 2 + sent,
                    &mut pcm,
                    || Instant::now() > limit,
                    |_| {},
                )
                .unwrap();
                for frame in pcm.as_chunks::<8>().0 {
                    if let Some(at) = first {
                        while tick <= Instant::now().duration_since(at) {
                            assert!(Instant::now() < limit);
                            consume(&mut [0f32; 480], 2, &mut rx, &counters, frames);
                            tick += Duration::from_millis(5);
                        }
                    }
                    while tx.is_full() {
                        let due = first.unwrap() + tick;
                        thread::sleep(due.saturating_duration_since(Instant::now()));
                        consume(&mut [0f32; 480], 2, &mut rx, &counters, frames);
                        tick += Duration::from_millis(5);
                    }
                    tx.push([
                        f32::from_le_bytes(frame[..4].try_into().unwrap()),
                        f32::from_le_bytes(frame[4..].try_into().unwrap()),
                    ])
                    .unwrap();
                    sent += 1;
                    if sent == RATE / 20 {
                        first = Some(Instant::now());
                    }
                }
                pressure.set((RATE / 4) as usize - tx.slots() < (RATE / 8) as usize);
                captured.extend(pcm);
            }
        });
        assert!(captured.iter().any(|&x| x != 0));
        if cold {
            reference = captured
        } else {
            assert!(captured == reference)
        }
        eprintln!(
            "cold={cold} 50ms_prefill_us={} simulated_underruns={}",
            first.unwrap().duration_since(begun).as_micros(),
            counters.underruns.load(Ordering::Relaxed)
        );
    }
}

#[test]
fn device_keeps_position_during_underrun_and_silences_after_end() {
    let (mut producer, mut consumer) = RingBuffer::new(8);
    let counters = Counters::default();
    producer.push([0.25, 0.5]).unwrap();
    let mut sample = [1.0; 4];
    consume(&mut sample, 2, &mut consumer, &counters, 2);
    assert_eq!(sample, [0.25, 0.5, 0.0, 0.0]);
    assert_eq!(counters.frames.load(Ordering::Relaxed), 1);
    assert_eq!(counters.underruns.load(Ordering::Relaxed), 1);
    producer.push([0.5, 0.25]).unwrap();
    consume(&mut sample, 2, &mut consumer, &counters, 2);
    assert_eq!(sample, [0.5, 0.25, 0.0, 0.0]);
    assert_eq!(counters.frames.load(Ordering::Relaxed), 2);
    assert_eq!(counters.underruns.load(Ordering::Relaxed), 1);
}

#[test]
fn output_callback_swaps_only_to_the_latest_prepared_audio_and_silences_pause() {
    let (mut controls, updates) = RingBuffer::new(2);
    let (retired, reclaimed) = RingBuffer::new(2);
    let mut output = CallbackOutput::new(updates, retired);
    let requested_at = Instant::now();
    let sample = |value| {
        let (mut producer, consumer) = RingBuffer::new(8);
        producer.push([value; 2]).unwrap();
        producer.push([value; 2]).unwrap();
        let counters = Arc::new(Counters::default());
        (
            CallbackInput {
                consumer,
                counters: counters.clone(),
                total: 2,
                requested_at,
            },
            counters,
        )
    };
    let (first, a) = sample(0.1);
    controls.push(first).ok().unwrap();
    let mut frame = [0.0f32; 2];
    output.fill(&mut frame, 2, 48_000, Duration::ZERO);
    assert_eq!(frame, [0.1; 2]);

    let (middle, b) = sample(0.2);
    let (latest, c) = sample(0.3);
    a.cancelled.store(true, Ordering::Release);
    controls.push(middle).ok().unwrap();
    b.cancelled.store(true, Ordering::Release);
    controls.push(latest).ok().unwrap();
    output.fill(&mut frame, 2, 48_000, Duration::ZERO);
    assert_eq!(frame, [0.3; 2]);
    assert_eq!(b.frames.load(Ordering::Relaxed), 0);
    assert_eq!(a.frames.load(Ordering::Relaxed), 1);
    assert_eq!(reclaimed.slots(), 2);

    c.cancelled.store(true, Ordering::Release);
    output.fill(&mut frame, 2, 48_000, Duration::ZERO);
    assert_eq!(frame, [0.0; 2]);
    assert_eq!(c.frames.load(Ordering::Relaxed), 1);
    assert_eq!(c.underruns.load(Ordering::Relaxed), 0);
}

#[test]
fn non_native_device_clock_receives_exact_resampled_frame_count() {
    let frames = 1921;
    let count = rescale(frames, 44_100, RATE);
    let mut converter = RateConverter::new(44_100, count).unwrap();
    let samples: Vec<_> = (0..frames)
        .flat_map(|_| [0.25f32.to_le_bytes(), (-0.25f32).to_le_bytes()])
        .flatten()
        .collect();
    let mut output = Vec::new();
    converter
        .write(&samples[..640 * 8], |frame| {
            output.push(frame);
            Ok(())
        })
        .unwrap();
    converter
        .write(&samples[640 * 8..], |frame| {
            output.push(frame);
            Ok(())
        })
        .unwrap();
    converter
        .finish(|frame| {
            output.push(frame);
            Ok(())
        })
        .unwrap();
    assert_eq!(output.len(), count as usize);
    assert!((output[500][0] - 0.25).abs() < 0.01);
    assert!((output[500][1] + 0.25).abs() < 0.01);
}

#[test]
fn stopped_generation_cannot_be_restarted_by_a_late_request() {
    let transport = Transport::default();
    assert!(transport.stop(2).is_none());
    transport
        .start(
            1,
            PathBuf::from("unused"),
            Some("unused".into()),
            PlayRequest {
                start_us: 0,
                revision: 0,
                audio_revision: None,
                end_us: None,
                stream: None,
                original: false,
            },
            None,
        )
        .unwrap();
    assert!(transport.status(1).is_none());
}
