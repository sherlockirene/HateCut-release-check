mod cache_files;
mod coverage;
mod flight;
#[cfg(test)]
use cache_files::reclaim_blocks;
use cache_files::{cache_file, cached_prefix, io_error, lock_file, maintain_block_budget};
pub(crate) use cache_files::{clear, generated_cache_file, size};
pub(crate) use coverage::{ready_for, ready_ranges};
#[cfg(test)]
mod lanes;
pub(crate) use flight::Jump;
mod playback_prefetch;
mod priority;
pub(crate) mod retained;
pub(crate) use priority::{PlaybackPressure, urgent};
mod sequential_speech;
mod speech_batch;
use crate::{
    live::{Error, Result},
    media::Asset,
    wave::{RATE, Range, source_frames},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fmt::Write,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, SystemTime},
};

pub(crate) const FRAME_BYTES: u64 = 8;
const CACHE_BLOCK_FRAMES: u64 = RATE * 2;
const SEEK_BLOCK_FRAMES: u64 = RATE * 4;
const SEEK_PREROLL: u64 = RATE * 2;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedPcm {
    pub stream_index: usize,
    pub sample_count: u64,
    pub cache_hit: bool,
}

pub(crate) struct CachedPcm {
    pub file: File,
    _project_guard: File,
}

pub(crate) fn directory(database: &Path) -> PathBuf {
    let mut name = database.as_os_str().to_os_string();
    name.push(".pcm-cache");
    PathBuf::from(name)
}

pub(crate) fn media_key(asset: &Asset, stream: usize) -> Result<String> {
    let metadata = asset.path.metadata().map_err(io_error)?;
    let modified = metadata.modified().map_err(io_error)?;
    let mut key = Sha256::new();
    key.update(b"v1:float32le:48000:stereo:container-origin\0");
    key.update(asset.path.as_os_str().as_encoded_bytes());
    key.update((stream as u64).to_le_bytes());
    key.update(metadata.len().to_le_bytes());
    key.update(format!("{modified:?}"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        for value in [
            metadata.dev(),
            metadata.ino(),
            metadata.ctime() as u64,
            metadata.ctime_nsec() as u64,
        ] {
            key.update(value.to_le_bytes());
        }
    }
    let mut name = String::with_capacity(64);
    for byte in key.finalize() {
        write!(name, "{byte:02x}").expect("writing to a string cannot fail");
    }
    Ok(name)
}

pub(crate) fn waveform(root: &Path, asset: &Asset, stream: usize) -> Result<Vec<f32>> {
    waveform_until(root, asset, stream, &|| Ok(()))
}

fn wait_wave(lock: &File, check: &dyn Fn() -> Result<()>) -> Result<()> {
    loop {
        check()?;
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(35)),
            Err(std::fs::TryLockError::Error(e)) => return Err(io_error(e)),
        }
    }
}

pub(crate) fn waveform_until(
    root: &Path,
    asset: &Asset,
    stream: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<Vec<f32>> {
    check()?;
    asset.track(stream)?;
    let key = media_key(asset, stream)?;
    let path = root.join(format!("{key}.peaks"));
    std::fs::create_dir_all(root).map_err(io_error)?;
    let guard = lock_file(&root.join("guard"))?;
    guard.lock_shared().map_err(io_error)?;
    let read = || -> Option<Vec<f32>> {
        let file = File::open(&path).ok()?;
        if file.metadata().ok()?.len() > 32_768 {
            return None;
        }
        let peaks: Vec<f32> = serde_json::from_reader(file).ok()?;
        (peaks.len() == crate::media::WAVEFORM_BUCKETS).then_some(peaks)
    };
    if let Some(peaks) = read() {
        return Ok(peaks);
    }
    let lock = lock_file(&root.join(format!("{key}.peaks-lock")))?;
    wait_wave(&lock, check)?;
    if let Some(peaks) = read() {
        return Ok(peaks);
    }
    let peaks = {
        // The same project may be open in the desktop and several CLI processes.
        // A dedicated waveform lane leaves playback prefetch able to decode.
        let lane = lock_file(&root.join("background-waveform.lock"))?;
        wait_wave(&lane, check)?;
        let _elapsed = crate::speech::timing::stage(crate::speech::timing::Stage::Waveform);
        crate::media::waveform_until(asset, stream, check)?
    };
    check()?;
    if media_key(asset, stream)? != key {
        return Err(Error::new(
            "PCM_SOURCE_CHANGED",
            "生成波形时源媒体发生变化。",
        ));
    }
    let temporary = tempfile::Builder::new()
        .prefix("decode-")
        .tempfile_in(root)
        .map_err(io_error)?;
    serde_json::to_writer(temporary.as_file(), &peaks)?;
    temporary
        .persist(path)
        .map_err(|error| io_error(error.error))?;
    Ok(peaks)
}

pub(crate) fn open(
    root: &Path,
    asset: &Asset,
    stream: usize,
    needed: u64,
) -> Result<(CachedPcm, PreparedPcm)> {
    asset.track(stream)?;
    let source_end = source_frames(asset)?;
    if needed == 0 || needed > source_end {
        return Err(Error::new("INVALID_WAVE_RANGE", "缓存位置超出源音频范围。"));
    }
    let key = media_key(asset, stream)?;
    let path = root.join(format!("{key}.f32le"));
    std::fs::create_dir_all(root).map_err(io_error)?;
    let project_guard = lock_file(&root.join("guard"))?;
    project_guard.lock_shared().map_err(io_error)?;
    let result = |file, sample_count, cache_hit| {
        (
            CachedPcm {
                file,
                _project_guard: project_guard,
            },
            PreparedPcm {
                stream_index: stream,
                sample_count,
                cache_hit,
            },
        )
    };
    if let Some((file, frames)) = cached_prefix(&path, needed, source_end)? {
        return Ok(result(file, frames, true));
    }

    let lock = lock_file(&root.join(format!("{key}.lock")))?;
    lock.lock().map_err(io_error)?;
    if let Some((file, frames)) = cached_prefix(&path, needed, source_end)? {
        return Ok(result(file, frames, true));
    }

    let frames = needed
        .div_ceil(CACHE_BLOCK_FRAMES)
        .saturating_mul(CACHE_BLOCK_FRAMES)
        .min(source_end);
    let output = tempfile::Builder::new()
        .prefix("decode-")
        .tempfile_in(root)
        .map_err(io_error)?;
    retained::allow_write(root, frames * FRAME_BYTES)?;
    let args = decode_args(asset, stream, frames, output.path());
    let args: Vec<_> = args.iter().map(|value| value.as_os_str()).collect();
    crate::media::ffmpeg::run("ffmpeg", &args)?;
    if media_key(asset, stream)? != key {
        return Err(Error::new(
            "PCM_SOURCE_CHANGED",
            "源媒体在缓存准备期间发生变化。",
        ));
    }
    if output.as_file().metadata().map_err(io_error)?.len() != frames * FRAME_BYTES {
        return Err(Error::new(
            "PCM_CACHE_IO",
            "解码结果的采样数与工程时钟不一致。",
        ));
    }
    let file = output
        .persist(path)
        .map_err(|error| io_error(error.error))?;
    if seek_clock(asset, stream).is_none() {
        sequential_speech::retire_covered(root, &key, frames, source_end);
    }
    Ok(result(file, frames, false))
}

fn decode_args(asset: &Asset, stream: usize, frames: u64, path: &Path) -> Vec<std::ffi::OsString> {
    sequential_args(
        asset,
        stream,
        Range {
            start: 0,
            end: frames,
        },
        path,
    )
}

fn sequential_args(
    asset: &Asset,
    stream: usize,
    range: Range,
    path: &Path,
) -> Vec<std::ffi::OsString> {
    let Range { start, end: frames } = range;
    let trim = if start == 0 {
        String::new()
    } else {
        format!("start_sample={start}:")
    };
    let filter = format!(
        "aresample={RATE}:async=1:first_pts=0,aformat=sample_fmts=flt:channel_layouts=stereo,apad=whole_len={frames},atrim={trim}end_sample={frames}"
    );
    [
        OsStr::new("-nostdin"),
        OsStr::new("-v"),
        OsStr::new("error"),
        OsStr::new("-y"),
        OsStr::new("-protocol_whitelist"),
        OsStr::new("file,pipe"),
        OsStr::new("-copyts"),
        OsStr::new("-start_at_zero"),
        OsStr::new("-i"),
        asset.path.as_os_str(),
        OsStr::new("-map"),
        OsStr::new(&format!("0:{stream}")),
        OsStr::new("-af"),
        OsStr::new(&filter),
        OsStr::new("-c:a"),
        OsStr::new("pcm_f32le"),
        OsStr::new("-f"),
        OsStr::new("f32le"),
        path.as_os_str(),
    ]
    .map(OsStr::to_os_string)
    .to_vec()
}

// Each block retains its own input, seek point, pre-roll and sample clock.
// Sharing a continuous AAC decode instead can change the PCM at block boundaries.
fn seek_decode_args<'a>(
    asset: &Asset,
    stream: usize,
    clock: SeekClock,
    blocks: impl IntoIterator<Item = (Range, &'a Path)>,
) -> Vec<std::ffi::OsString> {
    let mut args = ["-nostdin", "-v", "error", "-y", "-copyts", "-start_at_zero"]
        .map(std::ffi::OsString::from)
        .to_vec();
    let mut outputs = Vec::<std::ffi::OsString>::new();
    for (index, (range, path)) in blocks.into_iter().enumerate() {
        let anchor = range.start.saturating_sub(SEEK_PREROLL);
        let start = range.start - anchor;
        let end = range.end - anchor;
        let seconds = format!(
            "{}.{:06}",
            anchor / RATE,
            (anchor % RATE) * 1_000_000 / RATE
        );
        let timestamp_filter = match clock {
            SeekClock::Exact => String::new(),
            SeekClock::AacLc(offset) => format!(
                "asettb=1/48000,asetpts=PTS+round((STARTPTS-({offset}))/1024)*1024-(STARTPTS-({offset})),"
            ),
        };

        args.extend([
            "-protocol_whitelist".into(),
            "file,pipe".into(),
            "-ss".into(),
            seconds.into(),
            "-noaccurate_seek".into(),
            "-i".into(),
            asset.path.as_os_str().to_owned(),
        ]);
        let filter = format!(
            "{timestamp_filter}aresample={RATE}:async=1:first_pts={anchor},aformat=sample_fmts=flt:channel_layouts=stereo,apad=whole_len={end},atrim=start_sample={start}:end_sample={end},asetpts=PTS-STARTPTS"
        );
        outputs.extend([
            "-map".into(),
            format!("{index}:{stream}").into(),
            "-af".into(),
            filter.into(),
            "-c:a".into(),
            "pcm_f32le".into(),
            "-f".into(),
            "f32le".into(),
            path.as_os_str().to_owned(),
        ]);
    }
    args.extend(outputs);
    args
}

#[derive(Clone, Copy)]
enum SeekClock {
    Exact,
    AacLc(i64),
}

fn seek_clock(asset: &Asset, stream: usize) -> Option<SeekClock> {
    seek_clock_mode(asset, stream, true)
}

fn seek_clock_mode(asset: &Asset, stream: usize, may_probe: bool) -> Option<SeekClock> {
    let track = asset.track(stream).ok()?;
    if track.sample_rate != Some(RATE as u32) {
        return None;
    }
    let codec = track.codec.as_deref()?;
    if track.time_base.as_deref() == Some("1/48000")
        && (codec == "flac"
            || (codec.starts_with("pcm_")
                && asset
                    .path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"))))
    {
        return Some(SeekClock::Exact);
    }
    if track.time_base.as_deref() != Some("1/1000") {
        return None;
    }
    let reprobe = || {
        if !may_probe {
            return None;
        }
        crate::media::probe(&asset.path)
            .ok()?
            .tracks
            .into_iter()
            .find(|track| track.stream_index == stream)
    };
    if codec == "aac"
        && asset.path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("mkv") || extension.eq_ignore_ascii_case("mka")
        })
    {
        let lc = track.aac_lc_1024.or_else(|| reprobe()?.aac_lc_1024)?;
        let origin = asset.media.start_us?;
        let offset = track.start_us?.checked_sub(origin)?;
        let frames = i64::try_from(crate::wave::to_frame(offset.unsigned_abs())).ok()?;
        return lc.then_some(SeekClock::AacLc(if offset.is_negative() {
            -frames
        } else {
            frames
        }));
    }
    if codec != "flac" {
        return None;
    }
    let block = track
        .flac_block_size
        .or_else(|| reprobe()?.flac_block_size)?;
    (u64::from(block) % (RATE / 1000) == 0).then_some(SeekClock::Exact)
}

struct Decoder {
    _usage: Option<File>,
    child: Child,
    output: tempfile::NamedTempFile,
    diagnostic: File,
    _lock: File,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) struct StreamingPcm<'a> {
    root: &'a Path,
    asset: &'a Asset,
    stream: usize,
    source_end: u64,
    key: String,
    path: PathBuf,
    cached: Option<(File, u64)>,
    decoder: Option<Decoder>,
    indexed: Option<SeekClock>,
    chunk: Option<(Range, File)>,
    prefetch: Option<(Range, playback_prefetch::Prefetch)>,
    _guard: File,
}

enum Demand<'a> {
    Speech,
    Preview,
    Jump(&'a mut Jump),
}

impl<'a> StreamingPcm<'a> {
    pub(crate) fn new(root: &'a Path, asset: &'a Asset, stream: usize) -> Result<Self> {
        Self::open_reader(root, asset, stream, false)
    }

    pub(crate) fn preview_next(root: &'a Path, asset: &'a Asset, stream: usize) -> Result<Self> {
        Self::open_reader(root, asset, stream, true)
    }

    fn open_reader(
        root: &'a Path,
        asset: &'a Asset,
        stream: usize,
        speculative: bool,
    ) -> Result<Self> {
        asset.track(stream)?;
        let source_end = source_frames(asset)?;
        let key = media_key(asset, stream)?;
        let path = root.join(format!("{key}.f32le"));
        std::fs::create_dir_all(root).map_err(io_error)?;
        let guard = lock_file(&root.join("guard"))?;
        if speculative {
            guard
                .try_lock_shared()
                .map_err(|_| Error::new("PCM_CACHE_BUSY", "缓存正在使用。"))?;
        } else {
            guard.lock_shared().map_err(io_error)?;
        }
        let cached = cached_prefix(&path, 1, source_end)?;
        let indexed = cached
            .as_ref()
            .is_none_or(|(_, frames)| *frames < source_end)
            .then(|| seek_clock_mode(asset, stream, !speculative))
            .flatten();
        Ok(Self {
            root,
            asset,
            stream,
            source_end,
            key,
            path,
            cached,
            decoder: None,
            indexed,
            chunk: None,
            prefetch: None,
            _guard: guard,
        })
    }

    pub(crate) fn is_indexed(&self) -> bool {
        self.indexed.is_some()
    }

    // Only a sequential miss would re-decode from the beginning. Indexed
    // blocks and an existing prefix already have their own reuse paths.
    pub(crate) fn sequential_revision(&self, end: u64) -> Option<&str> {
        (self.indexed.is_none() && self.cached.as_ref().is_none_or(|(_, frames)| *frames < end))
            .then_some(&self.key)
    }

    pub(crate) fn verify_source(&self) -> Result<()> {
        verify_revision(self.asset, self.stream, &self.key)
    }

    pub(crate) fn read(
        &mut self,
        start: u64,
        block: &mut [u8],
        cancelled: impl Fn() -> bool,
        activity: impl FnMut(Option<Range>),
    ) -> Result<()> {
        self.read_mode(start, block, cancelled, activity, Demand::Preview)
    }

    pub(crate) fn read_jump(
        &mut self,
        jump: &mut Jump,
        start: u64,
        block: &mut [u8],
        cancelled: impl Fn() -> bool,
        activity: impl FnMut(Option<Range>),
    ) -> Result<()> {
        jump.retain_matching(self, start);
        let result = self.read_mode(start, block, cancelled, activity, Demand::Jump(jump));
        if !matches!(&result,Err(e) if e.code=="PLAYBACK_STOPPED") {
            jump.clear();
        }
        result
    }

    pub(crate) fn read_speech(
        &mut self,
        start: u64,
        block: &mut [u8],
        cancelled: impl Fn() -> bool,
    ) -> Result<()> {
        self.read_mode(start, block, cancelled, |_| {}, Demand::Speech)
    }

    fn read_mode(
        &mut self,
        start: u64,
        block: &mut [u8],
        cancelled: impl Fn() -> bool,
        mut activity: impl FnMut(Option<Range>),
        mut demand: Demand<'_>,
    ) -> Result<()> {
        let speech = matches!(demand, Demand::Speech);
        if cancelled() {
            return Err(stopped());
        }
        let needed = start + block.len() as u64 / FRAME_BYTES;
        if let Some((file, frames)) = &mut self.cached
            && needed <= *frames
        {
            return read_bytes(file, start, block);
        }
        let sequential = self.indexed.is_none();
        // A continuous prefix can legitimately replace its covered blocks.
        // Split a playback read straddling that boundary rather than forcing
        // a new decoder despite full coverage. Preserve the established
        // independent AAC seek clock for indexed speech requests.
        let (start, block) = if let Some((file, frames)) = &mut self.cached
            && start < *frames
            && (!speech || sequential)
        {
            let (head, tail) = block.split_at_mut(((*frames - start) * FRAME_BYTES) as usize);
            read_bytes(file, start, head)?;
            (*frames, tail)
        } else {
            (start, block)
        };
        if sequential && self.decoder.is_none() && self.read_published(start, block, &cancelled)? {
            return Ok(());
        }
        if self.indexed.is_some() {
            match self.read_indexed(start, block, &cancelled, &mut activity, &mut demand) {
                Ok(()) => return Ok(()),
                Err(error) if error.code == "PCM_SEEK_UNAVAILABLE" => {
                    self.prefetch.take();
                    self.indexed = None;
                }
                Err(error) => return Err(error),
            }
        }
        activity(Some(Range { start, end: needed }));
        let result = self.read_sequential(start, block, cancelled, sequential && speech);
        activity(None);
        result
    }

    fn block_range(&self, start: u64) -> Range {
        let start = start / SEEK_BLOCK_FRAMES * SEEK_BLOCK_FRAMES;
        Range {
            start,
            end: (start + SEEK_BLOCK_FRAMES).min(self.source_end),
        }
    }

    fn block_path(&self, part: Range, extension: &str) -> PathBuf {
        self.root
            .join(format!("{}-{}.{extension}", self.key, part.start))
    }

    fn opened_block(&self, part: Range) -> Result<Option<File>> {
        let Some(file) = cache_file(&self.block_path(part, "f32le"))? else {
            return Ok(None);
        };
        Ok((file.metadata().map_err(io_error)?.len() == part.len() * FRAME_BYTES).then_some(file))
    }

    fn start_block(&self, part: Range) -> Result<Option<Decoder>> {
        let lock = lock_file(&self.block_path(part, "lock"))?;
        match lock.try_lock() {
            Ok(()) => {
                if self.opened_block(part)?.is_some() {
                    return Ok(None);
                }
                self.spawn_decoder(lock, Some(part)).map(Some)
            }
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(io_error(error)),
        }
    }

    fn read_indexed(
        &mut self,
        mut start: u64,
        mut block: &mut [u8],
        cancelled: &impl Fn() -> bool,
        activity: &mut impl FnMut(Option<Range>),
        demand: &mut Demand<'_>,
    ) -> Result<()> {
        let speech = matches!(demand, Demand::Speech);
        let mut batch_end = speech.then_some(start + block.len() as u64 / FRAME_BYTES);
        while !block.is_empty() {
            let part = self.block_range(start);
            if self.chunk.as_ref().is_none_or(|(range, _)| *range != part) {
                let file = self.await_block(part, cancelled, activity, &mut batch_end, demand)?;
                let _ = file.set_modified(SystemTime::now());
                self.chunk = Some((part, file));
            }
            let frames = (part.end - start).min(block.len() as u64 / FRAME_BYTES);
            let bytes = (frames * FRAME_BYTES) as usize;
            let (_, file) = self.chunk.as_mut().unwrap();
            read_bytes(file, start - part.start, &mut block[..bytes])?;
            start += frames;
            block = &mut block[bytes..];
            if !speech && part.end < self.source_end && part.end.saturating_sub(start) < RATE {
                self.keep_prefetch()?;
                if self.prefetch.is_none() {
                    let next = self.block_range(part.end);
                    if self.opened_block(next)?.is_none() {
                        self.prefetch = self.start_prefetch(next)?;
                    }
                }
            }
            activity(self.prefetch.as_ref().map(|(pending, _)| *pending));
        }
        Ok(())
    }

    fn await_block(
        &mut self,
        range: Range,
        cancelled: &impl Fn() -> bool,
        activity: &mut impl FnMut(Option<Range>),
        batch_end: &mut Option<u64>,
        demand: &mut Demand<'_>,
    ) -> Result<File> {
        if let Some(file) = self.opened_block(range)? {
            return Ok(file);
        }
        if let Some(end) = *batch_end
            && range.end < end
            && !self.prepare_speech_batch(range, end, cancelled)?
        {
            // An incompatible FFmpeg can still use the original single-block path.
            *batch_end = None;
        }
        if self
            .prefetch
            .as_ref()
            .is_some_and(|(pending, _)| *pending != range)
        {
            self.prefetch.take();
        }
        let path = self.block_path(range, "f32le");
        let ticket = flight::Flight::join(&path, range);
        loop {
            if cancelled() {
                if let Demand::Jump(jump) = demand {
                    jump.handoff(&ticket, &self._guard);
                }
                return Err(stopped());
            }
            if let Some(file) = self.opened_block(range)? {
                return Ok(file);
            }
            activity(Some(range));
            self.keep_prefetch()?;
            if self.prefetch.is_none()
                && ticket.poll(self.asset, self.stream, &self.key, range, Some(self))?
            {
                continue;
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    fn read_sequential(
        &mut self,
        start: u64,
        block: &mut [u8],
        cancelled: impl Fn() -> bool,
        speech: bool,
    ) -> Result<()> {
        let needed = start + block.len() as u64 / FRAME_BYTES;
        loop {
            if cancelled() {
                return Err(Error::new("PLAYBACK_STOPPED", "试听已停止。"));
            }
            if let Some((file, frames)) = &mut self.cached
                && needed <= *frames
            {
                return read_bytes(file, start, block);
            }
            if let Some(decoder) = &mut self.decoder {
                if let Some(status) = decoder.child.try_wait().map_err(io_error)? {
                    if !status.success() {
                        decoder.diagnostic.rewind().map_err(io_error)?;
                        let mut output = Vec::new();
                        (&decoder.diagnostic)
                            .take(4096)
                            .read_to_end(&mut output)
                            .map_err(io_error)?;
                        return Err(Error::new(
                            "PCM_CACHE_IO",
                            String::from_utf8_lossy(&output).trim().to_owned(),
                        ));
                    }
                    self.finish()?;
                    continue;
                }
                let file = decoder.output.as_file_mut();
                if file.metadata().map_err(io_error)?.len() >= needed * FRAME_BYTES {
                    return read_bytes(file, start, block);
                }
            } else {
                if let Some(file) = cached_prefix(&self.path, needed, self.source_end)? {
                    self.cached = Some(file);
                    continue;
                }
                let lock = lock_file(&self.root.join(format!("{}.lock", self.key)))?;
                match lock.try_lock() {
                    Ok(()) => {
                        if let Some(file) = cached_prefix(&self.path, needed, self.source_end)? {
                            self.cached = Some(file);
                            continue;
                        }
                        // The writer we waited for may have published speech blocks,
                        // not a single prefix. Recheck under the shared source lock.
                        if speech && self.bounded_window(start, needed) {
                            return self.decode_speech_window(lock, start, block, &cancelled);
                        }
                        if self.read_published(start, block, &cancelled)? {
                            return Ok(());
                        }
                        self.decoder = Some(self.spawn_decoder(lock, None)?);
                    }
                    Err(std::fs::TryLockError::WouldBlock) => {}
                    Err(std::fs::TryLockError::Error(error)) => return Err(io_error(error)),
                }
            }
            thread::sleep(Duration::from_millis(4));
        }
    }

    fn spawn_decoder(&self, lock: File, range: Option<Range>) -> Result<Decoder> {
        retained::allow_write(
            self.root,
            range.map_or(self.source_end, Range::len) * FRAME_BYTES,
        )?;
        let output = tempfile::Builder::new()
            .prefix("decode-")
            .tempfile_in(self.root)
            .map_err(io_error)?;
        let args = match range {
            Some(part) => seek_decode_args(
                self.asset,
                self.stream,
                self.indexed.unwrap(),
                [(part, output.path())],
            ),
            None => decode_args(self.asset, self.stream, self.source_end, output.path()),
        };
        Self::launch_decoder(lock, output, args)
    }

    fn launch_decoder(
        lock: File,
        output: tempfile::NamedTempFile,
        args: Vec<std::ffi::OsString>,
    ) -> Result<Decoder> {
        Self::launch(lock, output, args, false)
    }

    fn launch(
        lock: File,
        output: tempfile::NamedTempFile,
        args: Vec<std::ffi::OsString>,
        pipe: bool,
    ) -> Result<Decoder> {
        let diagnostic = tempfile::tempfile().map_err(io_error)?;
        let usage = crate::components::usage_guard()?;
        for executable in crate::media::ffmpeg::executables("ffmpeg") {
            match Command::new(executable)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(if pipe { Stdio::piped() } else { Stdio::null() })
                .stderr(Stdio::from(diagnostic.try_clone().map_err(io_error)?))
                .spawn()
            {
                Ok(child) => {
                    crate::perf::scope::launched();
                    return Ok(Decoder {
                        _usage: usage,
                        child,
                        output,
                        diagnostic,
                        _lock: lock,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(io_error(error)),
            }
        }
        Err(Error::new("MEDIA_TOOL_MISSING", "未找到 FFmpeg。"))
    }

    fn finish(&mut self) -> Result<()> {
        let decoder = self.decoder.as_ref().unwrap();
        self.verify_source()?;
        if decoder.output.as_file().metadata().map_err(io_error)?.len()
            != self.source_end * FRAME_BYTES
        {
            return Err(Error::new(
                "PCM_CACHE_IO",
                "解码结果的采样数与工程时钟不一致。",
            ));
        }
        // Rename while the source writer lock is held. Keep a new read handle
        // so this session reads the same file as subsequent sessions.
        std::fs::rename(decoder.output.path(), &self.path).map_err(io_error)?;
        self.cached = cached_prefix(&self.path, self.source_end, self.source_end)?;
        if self.cached.is_some() && seek_clock(self.asset, self.stream).is_none() {
            sequential_speech::retire_covered(
                self.root,
                &self.key,
                self.source_end,
                self.source_end,
            );
        }
        self.decoder.take();
        Ok(())
    }
}

impl Drop for StreamingPcm<'_> {
    fn drop(&mut self) {
        self.prefetch.take();
        if let Some(decoder) = &mut self.decoder
            && decoder
                .child
                .try_wait()
                .ok()
                .flatten()
                .is_some_and(|status| status.success())
        {
            let _ = self.finish();
        }
    }
}

fn verify_revision(asset: &Asset, stream: usize, key: &str) -> Result<()> {
    if media_key(asset, stream)? != key {
        return Err(Error::new(
            "PCM_SOURCE_CHANGED",
            "源媒体在缓存准备期间发生变化。",
        ));
    }
    Ok(())
}

fn stopped() -> Error {
    Error::new("PLAYBACK_STOPPED", "试听已停止。")
}

fn read_bytes(file: &mut File, start: u64, block: &mut [u8]) -> Result<()> {
    file.seek(SeekFrom::Start(start * FRAME_BYTES))
        .map_err(io_error)?;
    file.read_exact(block).map_err(io_error)
}

#[cfg(test)]
mod tests;
