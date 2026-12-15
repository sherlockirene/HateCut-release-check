//! Keep the original sample clock. Only trim *after* normalization, never seek.
//! Only the blocks covered by this speech window are retained for other readers.
use super::*;
use std::{
    fs,
    io::{self, Write},
};

// 28 s of speech input can straddle eight 4 s blocks. At most
// 12,288,000 bytes of normalized samples drain through the bounded pipe.
const MAX_WINDOW_BLOCKS: u64 = 8;

// A later, successful sequential render may replace sparse blocks with one
// continuous file. Retire only this revision's fully covered, well-formed blocks
// under its writer lock. An in-use open handle stays valid across the unlink.
pub(super) fn retire_covered(root: &Path, key: &str, through: u64, source_end: u64) {
    let Ok(entries) = root.read_dir() else { return };
    let prefix = format!("{key}-");
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(start) = name
            .to_str()
            .and_then(|n| n.strip_prefix(&prefix))
            .and_then(|n| n.strip_suffix(".f32le"))
            .and_then(|n| n.parse::<u64>().ok())
            .filter(|&n| n < through && n % SEEK_BLOCK_FRAMES == 0)
        else {
            continue;
        };
        let end = (start + SEEK_BLOCK_FRAMES).min(source_end);
        if end <= through
            && name == OsStr::new(&format!("{prefix}{start}.f32le"))
            && entry
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == (end - start) * FRAME_BYTES)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

impl StreamingPcm<'_> {
    pub(super) fn bounded_window(&self, start: u64, end: u64) -> bool {
        start < end
            && end <= self.source_end
            && end - self.block_range(start).start <= MAX_WINDOW_BLOCKS * SEEK_BLOCK_FRAMES
    }

    // Independent readers, including playback, may reuse completed blocks even
    // when the source has no sample-exact seek. A miss uses the legacy reader.
    pub(super) fn read_published(
        &mut self,
        mut start: u64,
        mut bytes: &mut [u8],
        cancelled: &impl Fn() -> bool,
    ) -> Result<bool> {
        while !bytes.is_empty() {
            if start >= self.source_end || !bytes.len().is_multiple_of(FRAME_BYTES as usize) {
                return Ok(false);
            }
            let part = self.block_range(start);
            if self.chunk.as_ref().is_none_or(|(span, _)| *span != part) {
                let Some(file) = self.opened_block(part)? else {
                    return Ok(false);
                };
                let _ = file.set_modified(SystemTime::now());
                self.chunk = Some((part, file));
            }
            if cancelled() {
                return Err(stopped());
            }
            let n = bytes.len().min(((part.end - start) * FRAME_BYTES) as usize);
            read_bytes(
                &mut self.chunk.as_mut().unwrap().1,
                start - part.start,
                &mut bytes[..n],
            )?;
            start += n as u64 / FRAME_BYTES;
            bytes = &mut bytes[n..];
        }
        Ok(true)
    }

    pub(super) fn decode_speech_window(
        &mut self,
        lock: File,
        start: u64,
        bytes: &mut [u8],
        cancelled: &impl Fn() -> bool,
    ) -> Result<()> {
        let end = start + bytes.len() as u64 / FRAME_BYTES;
        let mut pos = start;
        let mut missing = Vec::new();
        while pos < end {
            if cancelled() {
                return Err(stopped());
            }
            let part = self.block_range(pos);
            if let Some(mut file) = self.opened_block(part)? {
                let _ = file.set_modified(SystemTime::now());
                let to = end.min(part.end);
                read_bytes(
                    &mut file,
                    pos - part.start,
                    &mut bytes[((pos - start) * FRAME_BYTES) as usize
                        ..((to - start) * FRAME_BYTES) as usize],
                )?;
            } else {
                missing.push(part);
            }
            pos = part.end;
        }
        let Some(first) = missing.first() else {
            return Ok(());
        };
        let region = Range {
            start: first.start,
            end: missing.last().unwrap().end,
        };
        let expected = region.len() * FRAME_BYTES;
        let args = sequential_args(self.asset, self.stream, region, Path::new("pipe:1"));
        let new_file = || {
            tempfile::Builder::new()
                .prefix("decode-")
                .tempfile_in(self.root)
                .map_err(io_error)
        };
        let mut decoder = Self::launch(lock, new_file()?, args, true)?;
        // Drain concurrently so cancellation never waits for a long prefix.
        // FFmpeg discards that prefix; no scratch copy of it reaches disk.
        let stdout = decoder.child.stdout.take().unwrap();
        let raw = thread::scope(|scope| -> Result<_> {
            let drain = thread::Builder::new()
                .spawn_scoped(scope, move || {
                    let mut data = Vec::with_capacity(expected as usize + 1);
                    stdout.take(expected + 1).read_to_end(&mut data)?;
                    Ok::<_, io::Error>(data)
                })
                .map_err(io_error)?;
            let status = loop {
                if cancelled() {
                    let _ = decoder.child.kill();
                    return Err(stopped());
                }
                match decoder.child.try_wait() {
                    Ok(Some(status)) => break status,
                    Ok(None) => thread::sleep(Duration::from_millis(4)),
                    Err(error) => {
                        let _ = decoder.child.kill();
                        return Err(io_error(error));
                    }
                }
            };
            let data = drain
                .join()
                .map_err(|_| Error::new("PCM_CACHE_IO", "音频读取中断。"))?
                .map_err(io_error)?;
            if !status.success() || data.len() != expected as usize {
                return Err(Error::new("PCM_CACHE_IO", "源音频未完整解码。"));
            }
            Ok(data)
        })?;
        self.verify_source()?;
        for (i, part) in missing.into_iter().enumerate() {
            if cancelled() {
                return Err(stopped());
            }
            let from = ((part.start - region.start) * FRAME_BYTES) as usize;
            retained::allow_write(self.root, part.len() * FRAME_BYTES)?;
            let data = &raw[from..from + (part.len() * FRAME_BYTES) as usize];
            let lo = part.start.max(start);
            let hi = part.end.min(end);
            let sub = |n: u64| (n * FRAME_BYTES) as usize;
            bytes[sub(lo - start)..sub(hi - start)]
                .copy_from_slice(&data[sub(lo - part.start)..sub(hi - part.start)]);
            if i != 0 {
                decoder.output = new_file()?;
            }
            decoder.output.write_all(data).map_err(io_error)?;
            if cancelled() {
                return Err(stopped());
            }
            self.verify_source()?;
            let path = self.block_path(part, "f32le");
            fs::rename(decoder.output.path(), &path).map_err(io_error)?;
            let _ = maintain_block_budget(self.root, &path);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use std::fs;

    fn fixture(root: &Path) -> Asset {
        let path = root.join("offset.mka");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=r=44100:d=93.123:f=330",
                    "-itsoffset",
                    "0.537",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=r=44100:d=92:f=875",
                    "-map",
                    "0:a",
                    "-map",
                    "1:a",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "48k"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        Asset {
            id: "generated".into(),
            media: crate::media::probe(&path).unwrap(),
            path,
            alignment_status: crate::media::AlignmentStatus::Pending,
            aligned_streams: vec![],
        }
    }

    #[test]
    fn sequential_speech_publishes_only_requested_blocks_for_playback() {
        let dir = tempfile::tempdir().unwrap();
        let asset = fixture(dir.path());
        let root = dir.path().join("streaming");
        let end = source_frames(&asset).unwrap();
        let (mut reference, _) = open(&dir.path().join("full"), &asset, 1, end).unwrap();
        let start = 12 * RATE + 1;
        let mut expected = vec![0; (11 * RATE * FRAME_BYTES) as usize];
        read_bytes(&mut reference.file, start, &mut expected).unwrap();
        let mut actual = vec![0; expected.len()];
        let mut reader = StreamingPcm::new(&root, &asset, 1).unwrap();
        assert!(!reader.is_indexed());
        reader.read_speech(start, &mut actual, || false).unwrap();
        drop(reader);
        assert!(expected.iter().any(|&x| x != 0) && actual == expected);
        assert_eq!(
            ready_ranges(&root, &asset, 1).unwrap(),
            vec![Range {
                start: 12 * RATE,
                end: 24 * RATE
            }]
        );
        assert!(ready_ranges(&root, &asset, 0).unwrap().is_empty());
        let mut player = StreamingPcm::new(&root, &asset, 1).unwrap();
        let lease = lock_file(&root.join(format!("{}.lock", player.key))).unwrap();
        lease.try_lock().unwrap();
        actual.fill(0);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        player
            .read(
                start,
                &mut actual,
                || std::time::Instant::now() > deadline,
                |_| {},
            )
            .unwrap();
        assert!(expected == actual && player.decoder.is_none());
        drop(lease);
        let (mut prefix, _) = open(&root, &asset, 1, 18 * RATE).unwrap();
        read_bytes(
            &mut prefix.file,
            start,
            &mut actual[..(RATE * FRAME_BYTES) as usize],
        )
        .unwrap();
        assert!(actual == expected);
        assert!(
            !player
                .block_path(player.block_range(start), "f32le")
                .exists()
        );
        assert!(
            player
                .block_path(player.block_range(17 * RATE), "f32le")
                .exists()
        );
        let _ = open(&root, &asset, 1, end).unwrap();
        assert_eq!(
            ready_ranges(&root, &asset, 1).unwrap(),
            vec![Range { start: 0, end }]
        );
        assert_eq!(
            fs::read_dir(&root)
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension() == Some(OsStr::new("f32le")))
                .count(),
            1
        );
        assert!(!fs::read_dir(&root).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("decode-")
        }));
    }

    #[test]
    fn sequential_blocks_preserve_overlaps_last_frame_and_revision() {
        let dir = tempfile::tempdir().unwrap();
        let asset = fixture(dir.path());
        let root = dir.path().join("overlap");
        let end = source_frames(&asset).unwrap();
        let (mut reference, _) = open(&dir.path().join("reference"), &asset, 1, end).unwrap();
        for (start, stop) in [
            (1, 5 * RATE + 1),
            (12 * RATE, 14 * RATE),
            (4 * RATE + 1, 20 * RATE + 1),
            (end - 317, end),
        ] {
            let mut expected = vec![0; ((stop - start) * FRAME_BYTES) as usize];
            read_bytes(&mut reference.file, start, &mut expected).unwrap();
            let mut actual = vec![0; expected.len()];
            let mut speech = StreamingPcm::new(&root, &asset, 1).unwrap();
            speech.read_speech(start, &mut actual, || false).unwrap();
            assert!(actual == expected);
            assert!(!speech.bounded_window(1, 32 * RATE + 1));
        }
        let ready = ready_ranges(&root, &asset, 1).unwrap();
        assert_eq!(
            ready,
            vec![
                Range {
                    start: 0,
                    end: 24 * RATE
                },
                Range {
                    start: 92 * RATE,
                    end
                }
            ]
        );
        let last = StreamingPcm::new(&root, &asset, 1)
            .unwrap()
            .block_path(ready[1], "f32le");
        reclaim_blocks(&root, SEEK_BLOCK_FRAMES * FRAME_BYTES, &last).unwrap();
        assert_eq!(ready_ranges(&root, &asset, 1).unwrap(), vec![ready[1]]);
        File::options()
            .write(true)
            .open(&asset.path)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(3))
            .unwrap();
        assert!(ready_ranges(&root, &asset, 1).unwrap().is_empty());
    }

    #[test]
    fn sequential_cancel_and_ffmpeg_failure_never_mark_scratch_ready() {
        let dir = tempfile::tempdir().unwrap();
        let asset = fixture(dir.path());
        let root = dir.path().join("cancel");
        let mut buf = vec![0; (5 * RATE * FRAME_BYTES) as usize];
        let mut reader = StreamingPcm::new(&root, &asset, 1).unwrap();
        let writer = root.join(format!("{}.lock", reader.key));
        assert_eq!(
            reader
                .read_speech(32 * RATE, &mut buf, || writer.exists())
                .unwrap_err()
                .code,
            "PLAYBACK_STOPPED"
        );
        lock_file(&writer).unwrap().try_lock().unwrap();
        assert!(ready_ranges(&root, &asset, 1).unwrap().is_empty());
        assert!(fs::read_dir(&root).unwrap().all(|f| {
            !f.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("decode-")
        }));
        fs::write(&asset.path, b"not a media file").unwrap();
        let mut reader = StreamingPcm::new(&root, &asset, 1).unwrap();
        assert!(reader.read_speech(32 * RATE, &mut buf, || false).is_err());
        assert!(ready_ranges(&root, &asset, 1).unwrap().is_empty());
        assert!(fs::read_dir(&root).unwrap().all(|f| {
            !f.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("decode-")
        }));
    }

    #[test]
    #[ignore = "diagnostic: uses FFmpeg to time real overlapping readers, no audio device"]
    fn simultaneous_cold_readers() {
        use std::time::Instant;
        for indexed in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let asset = if indexed {
                let path = dir.path().join("indexed.mka");
                assert!(
                    Command::new("ffmpeg")
                        .args([
                            "-nostdin",
                            "-v",
                            "error",
                            "-f",
                            "lavfi",
                            "-i",
                            "sine=r=48000:d=95:f=483",
                            "-c:a",
                            "aac"
                        ])
                        .arg(&path)
                        .status()
                        .unwrap()
                        .success()
                );
                Asset {
                    media: crate::media::probe(&path).unwrap(),
                    path,
                    id: "indexed".into(),
                    alignment_status: crate::media::AlignmentStatus::Pending,
                    aligned_streams: vec![],
                }
            } else {
                fixture(dir.path())
            };
            for iteration in 0..3 {
                for same in [true, false] {
                    let root = dir.path().join(format!("cold-{iteration}-{same}"));
                    let begin = 12 * RATE + 1;
                    let pos = if same { 16 * RATE + 1 } else { 72 * RATE + 1 };
                    let mut speech = StreamingPcm::new(&root, &asset, 0).unwrap();
                    let mut playback = StreamingPcm::new(&root, &asset, 0).unwrap();
                    assert_eq!(speech.is_indexed(), indexed);
                    let held = if indexed {
                        speech.block_path(speech.block_range(16 * RATE), "lock")
                    } else {
                        root.join(format!("{}.lock", speech.key))
                    };
                    assert!(ready_ranges(&root, &asset, 0).unwrap().is_empty());
                    let (send, recv) = std::sync::mpsc::channel();
                    let deadline = Instant::now() + Duration::from_secs(15);
                    let mut audio = vec![0; (22 * RATE * FRAME_BYTES) as usize];
                    let mut sample = vec![0; 4096 * FRAME_BYTES as usize];
                    let mut producer_exit = None;
                    let mut player_exit = None;
                    thread::scope(|scope| {
                        let playback = &mut playback;
                        let sample = &mut sample;
                        let player_exit = &mut player_exit;
                        let join = scope.spawn(move || {
                            recv.recv_timeout(Duration::from_secs(5)).unwrap();
                            let at = Instant::now();
                            playback
                                .read(pos, sample, || Instant::now() > deadline, |_| {})
                                .unwrap();
                            *player_exit = Some((at, Instant::now()));
                        });
                        let sent = std::cell::Cell::new(false);
                        speech
                            .read_speech(begin, &mut audio, || {
                                if !sent.get()
                                    && held.is_file()
                                    && matches!(
                                        lock_file(&held).unwrap().try_lock(),
                                        Err(fs::TryLockError::WouldBlock)
                                    )
                                {
                                    sent.set(true);
                                    send.send(()).unwrap();
                                }
                                Instant::now() > deadline
                            })
                            .unwrap();
                        producer_exit = Some(Instant::now());
                        join.join().unwrap();
                    });
                    assert!(sample.iter().any(|x| *x != 0));
                    let (at, finish) = player_exit.unwrap();
                    let producer_exit = producer_exit.unwrap();
                    if same {
                        let offset = ((pos - begin) * FRAME_BYTES) as usize;
                        assert!(sample == audio[offset..offset + sample.len()]);
                        assert!(playback.decoder.is_none());
                    }
                    let mut warm = vec![0; sample.len()];
                    let hot = Instant::now();
                    playback
                        .read(pos, &mut warm, || Instant::now() > deadline, |_| {})
                        .unwrap();
                    let us = hot.elapsed().as_micros();
                    assert!(warm == sample);
                    eprintln!(
                        "concurrent indexed={indexed} same={same} warm_us={us} first_pcm_ms={} producer_ms={} player_first={}",
                        finish.duration_since(at).as_millis(),
                        producer_exit.saturating_duration_since(at).as_millis(),
                        finish < producer_exit
                    );
                }
            }
        }
    }
}
