//! Full playback retention uses normal playback files, not a second PCM tree.
//! Indexed: original per-block seek/pre-roll and max six outputs per process.
//! Sequential: one decoder through the last hole, bounded pipe, no writer
//! lease over the whole prefix. Publish complete four-second blocks only.
use super::*;
use crate::project::background::Work;
use std::{
    collections::HashSet,
    io::Write as _,
    sync::{Mutex, atomic::Ordering::Acquire, mpsc},
    time::Instant,
};

// Headroom covers locks, allocation rounding, staging and simultaneous edits.
const RESERVE: u64 = 1 << 30;
const YIELD: Duration = Duration::from_millis(40);
static LANE: Mutex<()> = Mutex::new(());

#[derive(Serialize, Debug, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Progress {
    pub(crate) ready_bytes: u64,
    pub(crate) total_bytes: u64,
    pub(crate) complete: bool,
}
struct Track<'a> {
    asset: &'a Asset,
    stream: usize,
    key: String,
    frames: u64,
}
fn tracks(assets: &[Asset]) -> Result<Vec<Track<'_>>> {
    let mut seen = HashSet::new();
    let mut list = Vec::new();
    for asset in assets {
        let frames = source_frames(asset)?;
        for track in &asset.media.tracks {
            let stream = track.stream_index;
            let key = media_key(asset, stream)?;
            if seen.insert(key.clone()) {
                list.push(Track {
                    asset,
                    stream,
                    key,
                    frames,
                });
            }
        }
    }
    Ok(list)
}
pub(crate) fn same_sources(a: &[Asset], b: &[Asset]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(l, r)| {
            l.id == r.id
                && l.path == r.path
                && l.media.duration_us == r.media.duration_us
                && l.media.tracks.iter().map(|t| t.stream_index).eq(r
                    .media
                    .tracks
                    .iter()
                    .map(|t| t.stream_index))
        })
}
fn too_large() -> Error {
    Error::new("PCM_SPACE", "素材过长，不能安全估算全部缓存空间。")
}
fn total(list: &[Track<'_>]) -> Result<u64> {
    list.iter().try_fold(0u64, |n, t| {
        n.checked_add(t.frames.checked_mul(FRAME_BYTES).ok_or_else(too_large)?)
            .ok_or_else(too_large)
    })
}
#[cfg(all(test, target_os = "macos"))]
thread_local! {static FIXTURE_SPACE: std::cell::Cell<Option<u64>>=const{std::cell::Cell::new(None)};}

#[cfg(target_os = "macos")]
fn available(path: &Path) -> Result<u64> {
    #[cfg(test)]
    if let Some(bytes) = FIXTURE_SPACE.get() {
        return Ok(bytes);
    }
    let v = rustix::fs::statvfs(path).map_err(|_| {
        Error::new(
            "PCM_SPACE",
            "无法检查项目盘空间，请检查权限或关闭全量缓存。",
        )
    })?;
    Ok(v.f_bavail.saturating_mul(v.f_frsize))
}
#[cfg(not(target_os = "macos"))]
fn available(_: &Path) -> Result<u64> {
    Err(Error::new(
        "PCM_SPACE",
        "当前设备不支持检查项目盘空间，可使用按需缓存。",
    ))
}
fn space(available: u64, missing: u64) -> Result<()> {
    if missing == 0 || available >= missing.saturating_add(RESERVE) {
        return Ok(());
    }
    let gb = |n: u64| n as f64 / 1e9;
    let deficit = (missing.saturating_add(RESERVE) - available).div_ceil(1_000_000);
    Err(Error::new(
        "PCM_SPACE",
        format!(
            "项目盘可用 {:.2} GB，尚需缓存 {:.2} GB，另预留 1 GiB；还差约 {} MB。可释放空间或关闭全量缓存。",
            gb(available),
            gb(missing),
            deficit
        ),
    ))
}
pub(crate) fn check_new(path: &Path, assets: &[Asset]) -> Result<()> {
    if assets.is_empty() {
        return Ok(());
    }
    let n = total(&tracks(assets)?)?;
    space(available(path)?, n)
}

// Check physical headroom on actual cold writes too, not just backfill.
// A concurrent playback/speech producer must not silently bypass the floor.
// The usual path is one statvfs per decoder, and no project DB read.
pub(super) fn allow_write(root: &Path, bytes: u64) -> Result<()> {
    let check = available(root).and_then(|n| space(n, bytes));
    if check.is_err() && crate::project::retention::pinned(root) {
        return check;
    }
    Ok(())
}

pub(crate) fn ensure_guard(root: &Path) -> Result<File> {
    std::fs::create_dir_all(root).map_err(io_error)?;
    if !root.symlink_metadata().map_err(io_error)?.is_dir() {
        return Err(Error::new("PCM_CACHE_IO", "缓存目录不可用。"));
    }
    lock_file(&root.join("guard"))
}

pub(crate) fn lease(root: &Path, stopped: impl Fn() -> bool) -> Result<(File, File)> {
    let guard = ensure_guard(root)?;
    guard
        .try_lock_shared()
        .map_err(|_| Error::new("PCM_CACHE_BUSY", "缓存正在清理，请稍后重试。"))?;
    let lane = lock_file(&root.join("background-pcm.lock"))?;
    wait_wave(&lane, &|| {
        if stopped() {
            Err(super::stopped())
        } else {
            Ok(())
        }
    })?;
    Ok((guard, lane))
}
fn coverage(root: &Path, list: &[Track<'_>]) -> Result<u64> {
    let mut frames = 0;
    for t in list {
        verify_revision(t.asset, t.stream, &t.key)?;
        for part in ready_ranges(root, t.asset, t.stream)? {
            frames += part.len();
        }
    }
    Ok(frames * FRAME_BYTES)
}
pub(crate) fn verified(root: &Path, assets: &[Asset], mut progress: Progress) -> Result<Progress> {
    let list = tracks(assets)?;
    progress.ready_bytes = coverage(root, &list)?;
    if progress.total_bytes == 0 {
        return Ok(progress);
    }
    if progress.ready_bytes != progress.total_bytes {
        return Err(Error::new("PCM_INCOMPLETE", "仍有片段尚未缓存，请重试。"));
    }
    progress.complete = true;
    Ok(progress)
}

struct Job<'a> {
    root: &'a Path,
    work: &'a Work,
    state: Progress,
    notify: &'a mut dyn FnMut(Progress),
    last: Instant,
}
impl Job<'_> {
    fn check(&self) -> Result<()> {
        if self.work.stopped() {
            return Err(stopped());
        }
        Ok(())
    }
    fn yield_to_playback(&self) -> Result<()> {
        while urgent(self.root) {
            self.check()?;
            thread::sleep(YIELD);
        }
        self.check()
    }
    fn added(&mut self, frames: u64) {
        self.state.ready_bytes = self
            .state
            .ready_bytes
            .saturating_add(frames * FRAME_BYTES)
            .min(self.state.total_bytes);
        if self.last.elapsed() >= Duration::from_millis(360) {
            (self.notify)(self.state);
            self.last = Instant::now();
        }
    }
}

pub(crate) fn fill(
    root: &Path,
    assets: &[Asset],
    work: &Work,
    mut notify: impl FnMut(Progress),
) -> Result<Progress> {
    let list = tracks(assets)?;
    let total_bytes = total(&list)?;
    // One immutable gap inventory. A concurrent publication into a hole is
    // credited exactly once, when the cursor reaches the already-hot block.
    let mut gaps_by_track = Vec::with_capacity(list.len());
    let mut missing = 0u64;
    for t in &list {
        if work.stopped() {
            return Err(stopped());
        }
        verify_revision(t.asset, t.stream, &t.key)?;
        let mut gaps = Vec::new();
        let mut pos = 0;
        for r in ready_ranges(root, t.asset, t.stream)? {
            if pos < r.start {
                gaps.push(Range {
                    start: pos,
                    end: r.start,
                });
            }
            pos = r.end;
        }
        if pos < t.frames {
            gaps.push(Range {
                start: pos,
                end: t.frames,
            });
        }
        missing += gaps.iter().map(|r| r.len() * FRAME_BYTES).sum::<u64>();
        gaps_by_track.push(gaps);
    }
    let state = Progress {
        total_bytes,
        ready_bytes: total_bytes - missing,
        complete: false,
    };
    notify(state);
    if missing == 0 {
        return Ok(state);
    }
    let mut job = Job {
        root,
        work,
        state,
        notify: &mut notify,
        last: Instant::now(),
    };
    let _lane = loop {
        job.check()?;
        match LANE.try_lock() {
            Ok(lock) => break lock,
            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => thread::sleep(YIELD),
        }
    };
    if space(available(root)?, missing).is_err() {
        // Foreground tasks may have published some of the same blocks
        // while waiting for this lane. Recount once if capacity is tight.
        let left = total_bytes.saturating_sub(coverage(root, &list)?);
        space(available(root)?, left)?;
    }
    for (track, gaps) in list.iter().zip(gaps_by_track) {
        if gaps.is_empty() {
            continue;
        }
        job.check()?;
        let reader = StreamingPcm::new(root, track.asset, track.stream)?;
        if reader.key != track.key {
            return Err(Error::new("PCM_SOURCE_CHANGED", "缓存准备期间素材已变化。"));
        }
        if reader.is_indexed() {
            for mut gap in gaps {
                while gap.start < gap.end {
                    job.yield_to_playback()?;
                    reader.verify_source()?;
                    let start = reader.block_range(gap.start).start;
                    let to = match reader
                        .fill_batch(start, gap.end, || work.stopped() || urgent(root))
                    {
                        Err(e) if e.code == "PLAYBACK_STOPPED" && !work.stopped() => continue,
                        result => result?,
                    };
                    if to == start {
                        thread::sleep(YIELD);
                        continue;
                    }
                    job.added(to - gap.start);
                    gap.start = to;
                    thread::sleep(if work.speech.load(Acquire) {
                        Duration::from_millis(260)
                    } else {
                        YIELD
                    });
                }
            }
        } else {
            reader.fill_sequential(&mut job, &gaps)?;
        }
        reader.verify_source()?;
    }
    for t in list {
        verify_revision(t.asset, t.stream, &t.key)?;
    }
    job.check()?;
    Ok(job.state)
}

impl StreamingPcm<'_> {
    fn fill_sequential(&self, job: &mut Job<'_>, gaps: &[Range]) -> Result<()> {
        // This format cannot seek exactly. Trim after resampling like speech.
        // Keep one process for all holes; the bounded pipe blocks during jumps.
        let first = self.block_range(gaps[0].start).start;
        let end = gaps.last().unwrap().end;
        job.yield_to_playback()?;
        // A different task may have finished the very same range while the
        // plan waited. Never re-decode an entirely hot sequential track.
        let hot = ready_ranges(self.root, self.asset, self.stream)?;
        if hot.len() == 1 && hot[0].start == 0 && hot[0].end == self.source_end {
            job.added(gaps.iter().map(|g| g.len()).sum());
            return Ok(());
        }
        let tmp = || {
            tempfile::Builder::new()
                .prefix("decode-")
                .tempfile_in(self.root)
                .map_err(io_error)
        };
        let args = sequential_args(
            self.asset,
            self.stream,
            Range { start: first, end },
            Path::new("pipe:1"),
        );
        let mut decoder = Self::launch(
            self._guard.try_clone().map_err(io_error)?,
            tmp()?,
            args,
            true,
        )?;
        let mut stdout = decoder.child.stdout.take().unwrap();
        let source = lock_file(&self.root.join(format!("{}.lock", self.key)))?;
        let (tx, rx) = mpsc::sync_channel(0);
        let read = thread::Builder::new()
            .spawn(move || -> std::io::Result<()> {
                let mut pos = first;
                while pos < end {
                    let until = (pos + SEEK_BLOCK_FRAMES).min(end);
                    let mut data = vec![0u8; ((until - pos) * FRAME_BYTES) as usize];
                    stdout.read_exact(&mut data)?;
                    if tx
                        .send((
                            Range {
                                start: pos,
                                end: until,
                            },
                            data,
                        ))
                        .is_err()
                    {
                        return Ok(());
                    }
                    pos = until;
                }
                if stdout.read(&mut [0])? != 0 {
                    return Err(std::io::Error::other("缓存音频过长。"));
                }
                Ok(())
            })
            .map_err(io_error)?;
        let mut tail = None;
        let result = (|| {
            let mut index = 0;
            loop {
                job.yield_to_playback()?;
                let (part, data) = match rx.recv_timeout(YIELD) {
                    Ok(v) => v,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                if part.start >= gaps[index].end {
                    index += 1;
                }
                let gap = gaps[index];
                if part.end <= gap.start {
                    continue;
                }
                if part.end == end {
                    tail = Some((part, data, gap.start));
                    continue;
                }
                self.publish_sequential(job, &source, part, &data, gap.start)?;
                if job.work.speech.load(Acquire) {
                    thread::sleep(YIELD);
                }
            }
            loop {
                job.check()?;
                if let Some(status) = decoder.child.try_wait().map_err(io_error)? {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(Error::new("PCM_CACHE_IO", "源音频未完整解码。"))
                    };
                }
                thread::sleep(YIELD);
            }
        })();
        drop(rx);
        if result.is_err() {
            let _ = decoder.child.kill();
        }
        let drained = read.join();
        result?;
        drained
            .map_err(|_| Error::new("PCM_CACHE_IO", "缓存读取中断。"))?
            .map_err(io_error)?;
        // Never publish the final hole until both exact EOF and process
        // success have been observed. Earlier complete blocks stay reusable.
        let (part, data, gap_start) =
            tail.ok_or_else(|| Error::new("PCM_CACHE_IO", "缓存尾段缺失。"))?;
        self.publish_sequential(job, &source, part, &data, gap_start)
    }

    fn publish_sequential(
        &self,
        job: &mut Job<'_>,
        source: &File,
        part: Range,
        data: &[u8],
        gap_start: u64,
    ) -> Result<()> {
        // No source writer lease while waiting for the pipe or UI.
        wait_wave(source, &|| job.yield_to_playback())?;
        self.verify_source()?;
        if self.opened_block(part)?.is_none()
            && cached_prefix(&self.path, part.end, self.source_end)?.is_none()
        {
            allow_write(self.root, data.len() as u64)?;
            let mut file = tempfile::Builder::new()
                .prefix("decode-")
                .tempfile_in(self.root)
                .map_err(io_error)?;
            file.write_all(data).map_err(io_error)?;
            self.verify_source()?;
            job.check()?;
            std::fs::rename(file.path(), self.block_path(part, "f32le")).map_err(io_error)?;
        }
        source.unlock().map_err(io_error)?;
        job.added(part.end - part.start.max(gap_start));
        Ok(())
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::{
        live::Store,
        project::{background, files::ImportMedia, retention},
    };
    use std::fs;

    fn fixture(indexed: bool) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let input = dir.join(if indexed { "tone.wav" } else { "pair.m4a" });
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=733:duration=14.5:sample_rate=48000",
        ]);
        if indexed {
            cmd.args(["-c:a", "pcm_s16le"]);
        } else {
            cmd.args([
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=311:duration=14.5:sample_rate=44100",
                "-map",
                "0:a",
                "-map",
                "1:a",
                "-ar",
                "44100",
                "-c:a",
                "aac",
            ]);
        }
        assert!(cmd.arg(&input).status().unwrap().success());
        let db = Store::create_with_cache(
            &dir,
            "缓存测试",
            vec![ImportMedia {
                input: input.clone(),
                stream: None,
                subtitle: None,
            }],
            true,
            true,
            None,
        )
        .unwrap();
        (tmp, db, input)
    }
    #[test]
    fn retained_space_counts_missing_only_and_includes_reserve() {
        assert!(space(0, 0).is_ok());
        assert!(space(RESERVE + 100, 100).is_ok());
        let e = space(RESERVE + 99, 100).unwrap_err();
        assert_eq!(e.code, "PCM_SPACE");
        assert!(e.message.contains("还差"));
    }
    #[test]
    fn retained_policy_is_per_project_and_applies_to_existing_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        for enabled in [true, false] {
            let db = Store::create_with_cache(
                &dir,
                if enabled { "完整" } else { "按需" },
                vec![],
                false,
                enabled,
                None,
            )
            .unwrap();
            let root = directory(&db);
            assert_eq!(retention::pinned(&root), enabled);
            if !enabled {
                assert!(
                    Store::open(&db)
                        .unwrap()
                        .fill_retained(&Work::default(), |_| panic!())
                        .unwrap()
                        .is_none()
                );
                assert!(!root.exists());
            }
            fs::create_dir_all(&root).unwrap();
            let path = root.join(format!("{}-0.f32le", "c".repeat(64)));
            // Sparse, temporary fixture: only metadata, no large write.
            File::create(&path)
                .unwrap()
                .set_len(2 * 1024 * 1024 * 1024 + 1)
                .unwrap();
            maintain_block_budget(&root, &root.join("keep")).unwrap();
            assert_eq!(path.exists(), enabled);
            if enabled {
                fs::remove_file(path).unwrap();
            }
        }
    }
    #[test]
    fn retained_budget_survives_reopen_and_only_trims_project_blocks() {
        let tmp = tempfile::tempdir().unwrap();
        let mut projects = Vec::new();
        for (name, mib, expected) in [
            ("默认", None, 2048),
            ("小", Some(512), 512),
            ("大", Some(8192), 8192),
        ] {
            let db = Store::create_with_cache(tmp.path(), name, vec![], false, false, mib).unwrap();
            projects.push((db, expected));
        }
        for (db, expected) in projects {
            let store = Store::open(&db).unwrap();
            assert!(!store.retain_playback().unwrap());
            let root = directory(&db);
            let budget = u64::from(expected as u32) << 20;
            assert_eq!(retention::block_budget(&root).unwrap(), Some(budget));
            fs::create_dir_all(&root).unwrap();
            let key = "a".repeat(64);
            let block = root.join(format!("{key}-0.f32le"));
            let current = root.join(format!("{key}-1.f32le"));
            let prefix = root.join(format!("{key}.f32le"));
            let peaks = root.join(format!("{key}.peaks"));
            // Sparse files exercise the real sweep without decoding or allocating gigabytes.
            File::create(&block)
                .unwrap()
                .set_len(1024_u64 << 20)
                .unwrap();
            File::create(&current).unwrap().set_len(1536).unwrap();
            File::create(&prefix)
                .unwrap()
                .set_len(4096_u64 << 20)
                .unwrap();
            fs::write(&peaks, b"[]").unwrap();
            maintain_block_budget(&root, &current).unwrap();
            assert_eq!(block.exists(), expected != 512);
            assert!(current.exists() && prefix.exists() && peaks.exists());
            // Emulate the next cold publication after the sweep interval.
            fs::remove_file(root.join("block-budget")).unwrap();
            File::create(&block)
                .unwrap()
                .set_len(2500_u64 << 20)
                .unwrap();
            maintain_block_budget(&root, &current).unwrap();
            assert_eq!(block.exists(), expected == 8192);
            assert!(current.exists() && prefix.exists() && peaks.exists());
        }
    }

    #[test]
    fn retained_invalid_budget_fails_before_creating_any_folder() {
        let tmp = tempfile::tempdir().unwrap();
        for mib in [0, 1, 511, 999, 3000, 16385, u32::MAX] {
            for retain in [true, false] {
                let err = Store::create_with_cache(
                    tmp.path(),
                    "未创建",
                    vec![],
                    false,
                    retain,
                    Some(mib),
                )
                .unwrap_err();
                assert_eq!(err.code, "PCM_INVALID_BUDGET");
                assert!(!tmp.path().join("未创建").exists());
            }
        }
    }

    #[test]
    fn retained_indexed_reuses_hits_repairs_holes_and_clear_disarms() {
        let (_tmp, db, input) = fixture(true);
        let root = directory(&db);
        let store = Store::open(&db).unwrap();
        let asset = &store.snapshot().unwrap().assets[0];
        let mut reader = StreamingPcm::new(&root, asset, 0).unwrap();
        assert!(reader.is_indexed());
        let part = reader.block_range(SEEK_BLOCK_FRAMES);
        let hit = reader.block_path(part, "f32le");
        let mut reference = vec![0; (part.len() * FRAME_BYTES) as usize];
        reader
            .read_speech(part.start, &mut reference, || false)
            .unwrap();
        let ts = hit.metadata().unwrap().modified().unwrap();
        let work = Work::default();
        let mut marks = vec![];
        let status = store
            .fill_retained(&work, |s| marks.push(s))
            .unwrap()
            .unwrap();
        assert_eq!(marks[0].ready_bytes, part.len() * FRAME_BYTES);
        assert!(marks.iter().all(|s| !s.complete));
        assert!(status.complete && status.ready_bytes == status.total_bytes);
        assert_eq!(ts, hit.metadata().unwrap().modified().unwrap());
        assert_eq!(fs::read(&hit).unwrap(), reference);
        let block = reader.block_path(reader.block_range(0), "f32le");
        let original = fs::read(&block).unwrap();
        fs::write(&block, [0, 1]).unwrap();
        assert!(verified(&root, &store.snapshot().unwrap().assets, status).is_err());
        assert!(
            store
                .fill_retained(&work, |_| {})
                .unwrap()
                .unwrap()
                .complete
        );
        assert_eq!(fs::read(block).unwrap(), original);
        assert_eq!(store.wave_clear_cache().unwrap_err().code, "PCM_CACHE_BUSY");
        assert!(retention::pinned(&root));
        drop(reader);
        let mut revision = fs::OpenOptions::new().append(true).open(&input).unwrap();
        revision.write_all(&[0, 0]).unwrap();
        assert!(ready_ranges(&root, asset, 0).unwrap().is_empty());
        assert!(Store::home_clear(&db, "fixture").unwrap() > 0);
        assert!(!retention::pinned(&root));
        assert!(
            Store::open(&db)
                .unwrap()
                .fill_retained(&work, |_| panic!())
                .unwrap()
                .is_none()
        );
        assert_eq!(size(&root).unwrap(), 0);
    }
    #[test]
    fn retained_sequential_multistream_blocks_match_independent_playback() {
        let (tmp, db, _) = fixture(false);
        let root = directory(&db);
        let store = Store::open(&db).unwrap();
        let asset = &store.snapshot().unwrap().assets[0];
        let len = source_frames(asset).unwrap();
        let mut expected = vec![];
        for track in &asset.media.tracks {
            let n = track.stream_index;
            let mut bytes = vec![0; (len * FRAME_BYTES) as usize];
            let reference = tmp.path().join("reference");
            let mut file = open(&reference, asset, n, len).unwrap().0.file;
            file.read_exact(&mut bytes).unwrap();
            expected.push(bytes);
            let mut reader = StreamingPcm::new(&root, asset, n).unwrap();
            assert!(!reader.is_indexed());
            let mut window = vec![0; 8000];
            reader
                .read_speech(SEEK_BLOCK_FRAMES + 1, &mut window, || false)
                .unwrap();
        }
        assert_eq!(expected.len(), 2);
        assert_ne!(&expected[0][8000..8080], &expected[1][8000..8080]);
        let report = store
            .fill_retained(&Work::default(), |_| {})
            .unwrap()
            .unwrap();
        assert!(report.complete);
        assert_eq!(report.total_bytes, 2 * len * FRAME_BYTES);
        for (i, reference) in expected.iter().enumerate() {
            let mut actual = vec![0; reference.len()];
            let mut reader = StreamingPcm::new(&root, asset, i).unwrap();
            assert!(!reader.path.exists(), "no additional full file");
            reader
                .read(0, &mut actual, || false, |_| panic!("must be hot"))
                .unwrap();
            assert!(actual == *reference, "PCM mismatch stream {i}");
        }
        assert!(store.wave_clear_cache().unwrap() > 0);
        assert!(!retention::pinned(&root));
    }
    #[test]
    fn retained_jump_yields_pause_and_home_clear_drain_the_worker() {
        let (_tmp, db, _) = fixture(true);
        let root = directory(&db);
        let pressure = PlaybackPressure::preparing(&root);
        let owner = "fixture";
        let serial = background::open(&db, owner).unwrap();
        let work = background::acquire(&db, owner, serial).unwrap();
        let (tx, rx) = mpsc::channel();
        let path = db.clone();
        let worker = thread::spawn(move || {
            Store::open(&path).unwrap().fill_retained(&work, |s| {
                let _ = tx.send(s);
            })
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(6)).unwrap().ready_bytes,
            0
        );
        assert!(background::busy_now(&db, owner, serial).unwrap());
        assert_eq!(clear(&root).unwrap_err().code, "PCM_CACHE_BUSY");
        thread::sleep(Duration::from_millis(120));
        assert_eq!(size(&root).unwrap(), 0);
        background::leave(&db, owner, serial, false).unwrap();
        Store::home_clear(&db, owner).unwrap();
        assert_eq!(worker.join().unwrap().unwrap_err().code, "PLAYBACK_STOPPED");
        drop(pressure);
        assert_eq!(size(&root).unwrap(), 0);
        assert!(!retention::pinned(&root));
    }

    #[test]
    fn retained_empty_project_is_persistent_but_clear_before_open_disarms() {
        // Preserve macOS's /var or /tmp system alias on the CLI path.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_owned();
        for home in [true, false] {
            let db = Store::create_with_cache(
                &dir,
                if home { "首页" } else { "命令行" },
                vec![],
                false,
                true,
                Some(4096),
            )
            .unwrap();
            let store = Store::open(&db).unwrap();
            assert_eq!(retention::block_budget(&directory(&db)).unwrap(), None);
            assert!(store.project_files().unwrap().retain_playback);
            assert!(!directory(&db).exists());
            let n = if home {
                Store::home_clear(&db, "fixture").unwrap()
            } else {
                store.wave_clear_cache().unwrap()
            };
            assert_eq!(n, 0);
            let reopened = Store::open(&db).unwrap();
            assert!(!reopened.retain_playback().unwrap());
            assert_eq!(
                retention::block_budget(&directory(&db)).unwrap(),
                Some(4096_u64 << 20)
            );
            assert!(
                reopened
                    .fill_retained(&Work::default(), |_| panic!())
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn retained_low_water_stops_pinned_writers_and_preserves_hot_data() {
        let (_tmp, db, _) = fixture(true);
        let store = Store::open(&db).unwrap();
        let root = directory(&db);
        let asset = &store.snapshot().unwrap().assets[0];
        let mut reader = StreamingPcm::new(&root, asset, 0).unwrap();
        let mut expected = [0; 800];
        reader.read_speech(0, &mut expected, || false).unwrap();
        let before = size(&root).unwrap();
        let missing = source_frames(asset).unwrap() * FRAME_BYTES - before;
        FIXTURE_SPACE.set(Some(RESERVE + missing - 1));
        assert_eq!(
            store
                .fill_retained(&Work::default(), |_| {})
                .unwrap_err()
                .code,
            "PCM_SPACE"
        );
        FIXTURE_SPACE.set(Some(RESERVE));
        assert_eq!(
            reader
                .read_speech(SEEK_BLOCK_FRAMES, &mut [0; 800], || false)
                .unwrap_err()
                .code,
            "PCM_SPACE"
        );
        assert_eq!(size(&root).unwrap(), before);
        let mut hot = [0; 800];
        reader.read_speech(0, &mut hot, || false).unwrap();
        assert_eq!(hot, expected);
        assert!(retention::pinned(&root));
        FIXTURE_SPACE.set(Some(RESERVE + missing));
        assert!(
            store
                .fill_retained(&Work::default(), |_| {})
                .unwrap()
                .unwrap()
                .complete
        );
        FIXTURE_SPACE.set(None);
    }

    #[test]
    fn retained_regular_only_and_no_speculative_double_count() {
        let (tmp, db, _) = fixture(true);
        let store = Store::open(&db).unwrap();
        let root = directory(&db);
        let asset = &store.snapshot().unwrap().assets[0];
        let mut reader = StreamingPcm::new(&root, asset, 0).unwrap();
        let other = tmp.path().join("other");
        File::create(&other)
            .unwrap()
            .set_len(reader.source_end * FRAME_BYTES)
            .unwrap();
        std::os::unix::fs::symlink(&other, &reader.path).unwrap();
        assert!(ready_ranges(&root, asset, 0).is_err());
        fs::remove_file(&reader.path).unwrap();
        let block = reader.block_path(reader.block_range(0), "f32le");
        std::os::unix::fs::symlink(&other, &block).unwrap();
        assert!(reader.opened_block(reader.block_range(0)).is_err());
        assert!(ready_ranges(&root, asset, 0).unwrap().is_empty());
        fs::remove_file(&block).unwrap();
        let mut first = true;
        let mut stamp = None;
        let report = store
            .fill_retained(&Work::default(), |progress| {
                if first {
                    first = false;
                    assert_eq!(progress.ready_bytes, 0);
                    reader.read_speech(1, &mut [0; 800], || false).unwrap();
                    stamp = Some(block.metadata().unwrap().modified().unwrap());
                    // Foreground filled one block since inventory. Space covers
                    // exactly the remaining holes, not the initial plan.
                    FIXTURE_SPACE.set(Some(
                        RESERVE + progress.total_bytes - SEEK_BLOCK_FRAMES * FRAME_BYTES,
                    ));
                }
            })
            .unwrap()
            .unwrap();
        FIXTURE_SPACE.set(None);
        assert_eq!(Some(block.metadata().unwrap().modified().unwrap()), stamp);
        assert!(report.complete);
        assert_eq!(size(&root).unwrap(), report.total_bytes);
    }

    #[test]
    fn retained_prefix_boundary_is_a_hot_continuous_read() {
        for indexed in [false, true] {
            let (tmp, db, _) = fixture(indexed);
            let store = Store::open(&db).unwrap();
            let root = directory(&db);
            let asset = &store.snapshot().unwrap().assets[0];
            let point = SEEK_BLOCK_FRAMES;
            drop(open(&root, asset, 0, point).unwrap());
            let report = store
                .fill_retained(&Work::default(), |_| {})
                .unwrap()
                .unwrap();
            assert!(report.complete);
            let mut reader = StreamingPcm::new(&root, asset, 0).unwrap();
            assert!(!reader.block_path(reader.block_range(0), "f32le").exists());
            let mut expected = [0; 16];
            let reference = open(&tmp.path().join("reference"), asset, 0, point + 1)
                .unwrap()
                .0;
            read_bytes(
                &mut reference.file.try_clone().unwrap(),
                point - 1,
                &mut expected,
            )
            .unwrap();
            let mut actual = [0; 16];
            reader
                .read(
                    point - 1,
                    &mut actual,
                    || false,
                    |busy| assert!(busy.is_none(), "cache miss across prefix"),
                )
                .unwrap();
            assert_eq!(actual, expected);
        }
    }
}
