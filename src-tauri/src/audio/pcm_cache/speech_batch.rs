//! Combine process startup, not sample clocks. The caller still reads ordinary
//! four-second cache files, so other readers never depend on this optimization.
use super::*;

const MAX_BLOCKS: usize = 6;

struct Pending {
    part: Range,
    lock: File,
    output: tempfile::NamedTempFile,
}

impl StreamingPcm<'_> {
    // Never wait for another writer while holding a preceding block's lock.
    fn reserve_speech_blocks(&self, mut part: Range, end: u64) -> Result<Vec<Pending>> {
        let mut pending = Vec::new();
        while part.start < end && part.start < self.source_end && pending.len() < MAX_BLOCKS {
            if self.opened_block(part)?.is_some() {
                break;
            }
            let lock = lock_file(&self.block_path(part, "lock"))?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => break,
                Err(std::fs::TryLockError::Error(e)) => return Err(io_error(e)),
            }
            if self.opened_block(part)?.is_some() {
                break;
            }
            let output = tempfile::Builder::new()
                .prefix("decode-")
                .tempfile_in(self.root)
                .map_err(io_error)?;
            pending.push(Pending { part, lock, output });
            if part.end >= end || part.end >= self.source_end {
                break;
            }
            part = self.block_range(part.end);
        }
        Ok(pending)
    }

    /// False disables batching for the rest of this request. A failed or short
    /// multi-output decode does not publish any of its temporary files.
    pub(super) fn prepare_speech_batch(
        &self,
        first: Range,
        end: u64,
        cancelled: &impl Fn() -> bool,
    ) -> Result<bool> {
        if cancelled() {
            return Err(stopped());
        }
        let pending = self.reserve_speech_blocks(first, end)?;
        if pending.len() < 2 {
            return Ok(true);
        }
        self.decode_reserved(pending, cancelled)
    }

    // Same exact seeks, per-block locks and atomic publish as foreground
    // speech. No extra prefetch, no temporary WAV, no speech timing events.
    pub(super) fn fill_batch(
        &self,
        start: u64,
        end: u64,
        cancelled: impl Fn() -> bool,
    ) -> Result<u64> {
        let part = self.block_range(start);
        if self.opened_block(part)?.is_some()
            || cached_prefix(&self.path, part.end, self.source_end)?.is_some()
        {
            return Ok(part.end);
        }
        let pending = self.reserve_speech_blocks(part, end)?;
        let Some(last) = pending.last().map(|p| p.part.end) else {
            return Ok(start);
        };
        if !self.decode_reserved(pending, &cancelled)? {
            return Err(Error::new(
                "PCM_CACHE_IO",
                "缓存补全未成功，已保留可用片段。",
            ));
        }
        Ok(last)
    }

    /// One batch only, with no wait for other writers and no sequential
    /// fallback. Never retain a reader or block lease while the model is idle.
    pub(crate) fn warm_speech(
        &self,
        start: u64,
        end: u64,
        cancelled: impl Fn() -> bool,
    ) -> Result<()> {
        if !self.is_indexed()
            || start >= end
            || end > self.source_end
            || urgent(self.root)
            || cancelled()
        {
            return Ok(());
        }
        let mut part = self.block_range(start);
        while self.opened_block(part)?.is_some()
            || self.cached.as_ref().is_some_and(|(_, n)| *n >= part.end)
        {
            if part.end >= end {
                return Ok(());
            }
            part = self.block_range(part.end);
        }
        let pending = self.reserve_speech_blocks(part, end)?;
        if !pending.is_empty() && !urgent(self.root) && !cancelled() {
            let _elapsed = crate::speech::timing::stage(crate::speech::timing::Stage::Prepare);
            let blocks = pending.len();
            let _prefetch = if crate::perf::scope::active() {
                let to_us = |frame: u64| frame.saturating_mul(1_000_000) / 48_000;
                crate::perf::timeline::audio(
                    "prefetch",
                    "decode_publish",
                    self.stream,
                    to_us(pending[0].part.start)..to_us(pending[blocks - 1].part.end),
                )
            } else {
                None
            };
            if self.decode_reserved(pending, &cancelled)? {
                crate::perf::scope::warmed(blocks);
            }
        }
        Ok(())
    }

    fn decode_reserved(
        &self,
        mut pending: Vec<Pending>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<bool> {
        retained::allow_write(
            self.root,
            pending.iter().map(|p| p.part.len() * FRAME_BYTES).sum(),
        )?;
        let first = pending[0].part;
        let args = seek_decode_args(
            self.asset,
            self.stream,
            self.indexed.unwrap(),
            pending.iter().map(|b| (b.part, b.output.path())),
        );
        let head = pending.remove(0);
        let mut decoder = match Self::launch_decoder(head.lock, head.output, args) {
            Ok(child) => child,
            // E.g. an unusually long input path can exceed the OS argument limit.
            Err(error) if error.code == "PCM_CACHE_IO" => {
                self.verify_source()?;
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        // Cancellation withdraws only this consumer. An already running
        // batch may also own the exact block requested by a live jump.
        // Never start another batch or publish stale source bytes for it.
        let wanted = |part| flight::Flight::waiting(self.block_path(part, "f32le"), part);
        let mut withdrawn = false;
        loop {
            withdrawn |= cancelled();
            if withdrawn && !wanted(first) && !pending.iter().any(|b| wanted(b.part)) {
                return Err(stopped());
            }
            if let Some(status) = decoder.child.try_wait().map_err(io_error)? {
                let blocks = || {
                    std::iter::once((first, &decoder.output))
                        .chain(pending.iter().map(|b| (b.part, &b.output)))
                };
                self.verify_source()?;
                if !status.success()
                    || !blocks().all(|(part, out)| {
                        out.as_file()
                            .metadata()
                            .is_ok_and(|m| m.len() == part.len() * FRAME_BYTES)
                    })
                {
                    return Ok(false);
                }
                for (part, out) in blocks() {
                    withdrawn |= cancelled();
                    if withdrawn && !wanted(part) {
                        continue;
                    }
                    self.verify_source()?;
                    let path = self.block_path(part, "f32le");
                    std::fs::rename(out.path(), &path).map_err(io_error)?;
                    let _ = maintain_block_budget(self.root, &path);
                }
                if withdrawn {
                    return Err(stopped());
                }
                return Ok(true);
            }
            thread::sleep(Duration::from_millis(4));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs};

    fn fixture(root: &Path) -> Asset {
        let path = root.join("indexed.wav");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=401:sample_rate=48000:duration=33.75",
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

    #[test]
    fn playback_prefetch_is_visible_during_a_cut_without_another_read() {
        use std::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let asset = fixture(root);
        let mut player = StreamingPcm::new(root, &asset, 0).unwrap();
        let mut speech = StreamingPcm::new(root, &asset, 0).unwrap();
        let mut frames = vec![0; 4096 * FRAME_BYTES as usize];
        let mut shared = frames.clone();
        let first = player.block_range(0);
        let next = player.block_range(first.end);
        let limit = Instant::now() + Duration::from_secs(3);
        player
            .read(
                first.end - RATE / 2,
                &mut frames,
                || Instant::now() > limit,
                |_| {},
            )
            .unwrap();
        assert!(player.prefetch.is_some());
        // The next clip uses another stream. This reader stays in the playback
        // plan, but won't be polled again. Speech must still see the next block.
        let at = Instant::now();
        let result = thread::scope(|scope| {
            let peaks = scope.spawn(|| waveform(root, &asset, 0).unwrap());
            let result = speech.read_speech(next.start + 1, &mut frames, || Instant::now() > limit);
            assert_eq!(peaks.join().unwrap().len(), crate::media::WAVEFORM_BUCKETS);
            result
        });
        eprintln!(
            "speech while playback reader parked + waveform: {:?}",
            at.elapsed()
        );
        assert!(
            result.is_ok(),
            "next block stranded until playback reader drops: {result:?}"
        );
        assert_eq!(
            ready_ranges(root, &asset, 0).unwrap(),
            vec![Range {
                start: 0,
                end: next.end
            }]
        );
        player
            .read(next.start + 1, &mut shared, || false, |_| {})
            .unwrap();
        assert!(shared == frames && frames.iter().any(|&s| s != 0));
    }

    #[test]
    fn abandoning_a_prefetch_releases_the_writer_and_never_relabels_old_audio() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let asset = fixture(root);
        let mut pcm = StreamingPcm::new(root, &asset, 0).unwrap();
        let part = pcm.block_range(0);
        let lock = pcm.block_path(part, "lock");
        pcm.prefetch = pcm.start_prefetch(part).unwrap();
        drop(pcm);
        lock_file(&lock).unwrap().try_lock().unwrap();
        let pcm = StreamingPcm::new(root, &asset, 0).unwrap();
        let next = pcm.block_range(part.end);
        let mut decoder = pcm.start_block(next).unwrap().unwrap();
        decoder.child.wait().unwrap();
        let destination = pcm.block_path(next, "f32le");
        fs::File::options()
            .write(true)
            .open(&asset.path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        let err = playback_prefetch::publish_if_ready(
            &mut decoder,
            &asset,
            0,
            &pcm.key,
            next,
            &destination,
        )
        .unwrap_err();
        assert_eq!(err.code, "PCM_SOURCE_CHANGED");
        drop(decoder);
        assert!(!destination.exists());
        assert!(ready_ranges(root, &asset, 0).unwrap().is_empty());
        assert!(
            fs::read_dir(root)
                .unwrap()
                .flatten()
                .all(|f| !f.file_name().to_string_lossy().starts_with("decode-"))
        );
    }

    #[test]
    fn stops_at_cached_or_locked_blocks_and_never_extends_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let asset = fixture(root);
        let mut pcm = StreamingPcm::new(root, &asset, 0).unwrap();
        let first = pcm.block_range(0);
        let end = pcm.source_end;
        let parts =
            |pcm: &StreamingPcm<'_>, end| pcm.reserve_speech_blocks(first, end).unwrap().len();
        assert_eq!(parts(&pcm, end), MAX_BLOCKS);
        assert_eq!(parts(&pcm, first.end), 1);
        assert_eq!(parts(&pcm, first.end + 1), 2);
        let third = pcm.block_range(first.end * 2);
        let lock = lock_file(&pcm.block_path(third, "lock")).unwrap();
        lock.try_lock().unwrap();
        assert_eq!(parts(&pcm, end), 2);
        // The first writer lock was released even though the third was busy.
        lock_file(&pcm.block_path(first, "lock"))
            .unwrap()
            .try_lock()
            .unwrap();
        drop(lock);
        let mut one = vec![0; FRAME_BYTES as usize];
        pcm.read_speech(third.end - 1, &mut one, || false).unwrap();
        assert_eq!(parts(&pcm, end), 2);
        assert_eq!(ready_ranges(root, &asset, 0).unwrap(), vec![third]);
        let tail = pcm.block_range(end - 1);
        assert_eq!(pcm.reserve_speech_blocks(tail, end).unwrap().len(), 1);
    }

    #[test]
    fn cancellation_and_source_changes_leave_no_partial_blocks_or_locks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let asset = fixture(root);
        let pcm = StreamingPcm::new(root, &asset, 0).unwrap();
        let first = pcm.block_range(0);
        for cancel in [true, false] {
            let checks = Cell::new(0);
            let err = pcm
                .prepare_speech_batch(first, first.end * 3, &|| {
                    checks.set(checks.get() + 1);
                    if checks.get() == 2 {
                        if cancel {
                            return true;
                        }
                        fs::File::options()
                            .write(true)
                            .open(&asset.path)
                            .unwrap()
                            .set_modified(SystemTime::UNIX_EPOCH)
                            .unwrap();
                    }
                    false
                })
                .unwrap_err();
            assert_eq!(
                err.code,
                if cancel {
                    "PLAYBACK_STOPPED"
                } else {
                    "PCM_SOURCE_CHANGED"
                }
            );
            assert!(fs::read_dir(root).unwrap().flatten().all(|f| {
                let name = f.file_name();
                let name = name.to_string_lossy();
                !name.starts_with("decode-") && !name.ends_with(".f32le")
            }));
            for i in 0..3 {
                let part = pcm.block_range(first.end * i);
                lock_file(&pcm.block_path(part, "lock"))
                    .unwrap()
                    .try_lock()
                    .unwrap();
            }
        }
    }

    #[test]
    #[ignore = "synthetic 30-minute/3-hour AAC seek acceptance (not a transcription benchmark)"]
    fn bounded_long_aac_windows() {
        use std::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let signal = root.join("signal.mka");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=947:sample_rate=48000:duration=32",
                    "-ac",
                    "2",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "40k",
                ])
                .arg(&signal)
                .status()
                .unwrap()
                .success()
        );
        for seconds in [1800u64, 10800] {
            let path = root.join(format!("{seconds}.mka"));
            assert!(
                Command::new("ffmpeg")
                    .args(["-nostdin", "-v", "error", "-stream_loop", "-1", "-i"])
                    .arg(&signal)
                    .args(["-t", &seconds.to_string(), "-c:a", "copy"])
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            let asset = Asset {
                id: "long".into(),
                media: crate::media::probe(&path).unwrap(),
                path,
                alignment_status: crate::media::AlignmentStatus::Pending,
                aligned_streams: vec![],
            };
            let reference = root.join(format!("reference-{seconds}"));
            let batched = root.join(format!("batched-{seconds}"));
            let mut a = StreamingPcm::new(&reference, &asset, 0).unwrap();
            let mut b = StreamingPcm::new(&batched, &asset, 0).unwrap();
            assert!(a.is_indexed() && b.is_indexed());
            assert!(b.source_end.abs_diff(seconds * RATE) < RATE);
            for begin in [0, seconds / 2, seconds - 24] {
                let start = begin * RATE + 1;
                let len = (b.source_end - start).min(24 * RATE);
                let mut expected = vec![0; (len * FRAME_BYTES) as usize];
                let mut actual = vec![0; expected.len()];
                let now = Instant::now();
                a.read(start, &mut expected, || false, |_| {}).unwrap();
                let single = now.elapsed();
                let now = Instant::now();
                b.read_speech(start, &mut actual, || false).unwrap();
                let combined = now.elapsed();
                assert!(actual == expected && actual.iter().any(|&v| v != 0));
                eprintln!("synthetic {seconds}s at {begin}s {single:?} => {combined:?}; identical");
            }
            let frames: u64 = ready_ranges(&batched, &asset, 0)
                .unwrap()
                .iter()
                .map(|r| r.len())
                .sum();
            assert!(frames <= 3 * 7 * SEEK_BLOCK_FRAMES);
            eprintln!(
                "synthetic {seconds}s: {} bytes in requested PCM blocks",
                frames * FRAME_BYTES
            );
        }
    }
}
