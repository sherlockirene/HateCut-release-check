mod alignment;
mod issues;
mod pcm_windows;
mod pipeline;
mod planning;
mod proxy;
mod punctuation;
mod queue;
mod read_ahead;
pub mod review;
mod runtime;
mod seam_repair;
mod stage;
mod status;
mod transcription;
mod writeback;
#[cfg(test)]
mod writeback_tests;

use super::{
    error::{Error, Result},
    store::Store,
};
use crate::{
    media::{AlignmentStatus, Asset, TrackDocument, Word},
    speech::{Profiles, Request, Worker, seams, timing},
    wave,
};
use alignment::{
    CueIssue, Refinement, cue_context, joined_neighbors, pieces, refine_cue,
    same_alignment_windows, units,
};
use queue::enqueue_refinement;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use writeback::publish_refinement;

use std::{
    io::Write,
    ops::Range,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

// Keep this identical in a packaged app, a development build and a regular CLI
// run. A measured trial can override the schedule without touching this setting.
pub(crate) fn pipeline_default() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        pipeline_allowed(
            native_intel_mac(),
            std::env::var_os("PODCAST_SPEECH_PIPELINE").as_deref(),
            std::thread::available_parallelism().map_or(0, |n| n.get()),
        )
    })
}

fn pipeline_allowed(intel: bool, option: Option<&std::ffi::OsStr>, cpus: usize) -> bool {
    intel && cpus >= 8 && option.is_none_or(|v| v == "1")
}

#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
fn native_intel_mac() -> bool {
    // An x86_64 binary can run on Apple Silicon through Rosetta. The
    // translation key may not exist on Intel; fail closed on other errors.
    let mut translated: libc::c_int = 0;
    let mut len = size_of_val(&translated);
    // SAFETY: read one integer into a local buffer of the stated size.
    let rc = unsafe {
        libc::sysctlbyname(
            c"sysctl.proc_translated".as_ptr(),
            std::ptr::from_mut(&mut translated).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 {
        len == size_of_val(&translated) && translated == 0
    } else {
        std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT)
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "x86_64")))]
fn native_intel_mac() -> bool {
    false
}

const ALIGN_BATCH_US: u64 = 16_000_000;
const ANNOTATION_BATCH_US: u64 = 16_000_000;
const ASR_TIMING_MARGIN_US: i64 = 200_000;
const ALIGNMENT_CONTEXT_US: i64 = 250_000;
const JOINT_ALIGNMENT_MAX_US: i64 = 30_000_000;
const PAUSES: &str = "CREATE TABLE IF NOT EXISTS speech_pauses(
    asset TEXT NOT NULL, stream INTEGER NOT NULL, PRIMARY KEY(asset,stream)
);";
// Build the unresolved source intervals once per statement. Expanding the asset
// JSON inside the per-chunk comparison holds a read transaction for seconds.
const ASR_BLOCKED: &str = "c.cues NOT IN ('[]','null') AND EXISTS (
    WITH blockers AS MATERIALIZED (
        SELECT a.asset,a.stream,a.source,
          COALESCE(json_extract(f.candidate,'$.startUs')-m.origin,a.start_us) AS lo,
          COALESCE(json_extract(f.candidate,'$.endUs')-m.origin,a.end_us) AS hi
        FROM speech_chunks a
        LEFT JOIN speech_asr_conflicts f ON a.status='review' AND f.chunk=a.id
        LEFT JOIN (
          SELECT json_extract(value,'$.id') AS asset, COALESCE(json_extract(value,'$.media.startUs'),0) AS origin
          FROM project p, json_each(p.state,'$.current.assets') WHERE p.id=1
        ) m ON f.chunk IS NOT NULL AND m.asset=a.asset
        WHERE a.cues='[]' AND a.status IN ('review','failed','queued','running')
    )
    SELECT 1 FROM blockers b WHERE b.asset=c.asset AND b.stream=c.stream AND b.source=c.source
      AND b.lo<c.end_us AND b.hi>c.start_us
)";
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS speech_generation (id INTEGER PRIMARY KEY CHECK(id=1), value INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS speech_chunks(
    id INTEGER PRIMARY KEY, asset TEXT NOT NULL, stream INTEGER NOT NULL,
    start_us INTEGER NOT NULL, end_us INTEGER NOT NULL, source TEXT NOT NULL,
    cues TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', error TEXT, model TEXT,
    UNIQUE(asset,stream,start_us,end_us,source,cues)
);
CREATE TABLE IF NOT EXISTS speech_asr_windows(
    chunk INTEGER PRIMARY KEY, version INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS speech_asr_conflicts(
    chunk INTEGER NOT NULL, cue TEXT NOT NULL, candidate TEXT NOT NULL,
    PRIMARY KEY(chunk,cue)
);
CREATE TABLE IF NOT EXISTS speech_seam_checks(
    chunk INTEGER NOT NULL, cue TEXT NOT NULL, candidate TEXT NOT NULL, model TEXT NOT NULL,
    PRIMARY KEY(chunk,cue)
);
CREATE TABLE IF NOT EXISTS speech_review_decisions(
    chunk INTEGER NOT NULL, cue TEXT NOT NULL, decision TEXT NOT NULL,
    PRIMARY KEY(chunk,cue)
);
CREATE TABLE IF NOT EXISTS speech_cue_failures(
    chunk INTEGER NOT NULL, cue TEXT NOT NULL, code TEXT NOT NULL, reason TEXT NOT NULL,
    PRIMARY KEY(chunk,cue)
);
CREATE TABLE IF NOT EXISTS speech_alignment_activity(
    chunk INTEGER PRIMARY KEY, intervals TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS speech_focus(
    id INTEGER PRIMARY KEY CHECK(id=1), asset TEXT NOT NULL, stream INTEGER NOT NULL, at_us INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS speech_priority(
    chunk INTEGER PRIMARY KEY, priority INTEGER NOT NULL
);
-- Priority belongs to one attempt. Explicit retries reassign it after enqueue.
CREATE TRIGGER IF NOT EXISTS speech_reset_priority BEFORE UPDATE OF status ON speech_chunks
WHEN NEW.status='queued' AND OLD.status NOT IN ('queued','running')
BEGIN
    DELETE FROM speech_priority WHERE chunk=OLD.id;
END;
CREATE TABLE IF NOT EXISTS speech_playback_budget(
    id INTEGER PRIMARY KEY CHECK(id=1), busy_until_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS speech_editor_lease(
    id INTEGER PRIMARY KEY CHECK(id=1), active_until_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS speech_source_interval ON speech_chunks(asset, stream, source, start_us);";

pub(super) struct AlignmentRequest<'a> {
    pub asset: &'a Asset,
    pub stream: usize,
    pub source: &'a str,
    pub cue: &'a Word,
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AlignmentInterval {
    start_us: u64,
    end_us: u64,
}

#[derive(Serialize)]
#[serde(
    tag = "phase",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum SpeechEvent {
    // Delivered to the renderer as a transcript watermark after commit.
    #[serde(skip)]
    AlignmentSaved {
        change: u64,
        revision: u64,
    },
    TranscriptSaved {
        change: u64,
        revision: u64,
    },
    AlignStarted {
        chunk: i64,
        asset_id: String,
        stream: usize,
        intervals: Vec<AlignmentInterval>,
    },
    AlignFinished {
        chunk: i64,
        asset_id: String,
        stream: usize,
        success: bool,
    },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
struct Cues(Vec<Word>);

#[derive(Clone)]
struct Chunk {
    id: i64,
    asset: String,
    stream: usize,
    start: u64,
    end: u64,
    source: String,
    cues: Cues,
}

pub(super) fn source_key(asset: &Asset) -> Result<String> {
    let metadata = std::fs::metadata(&asset.path)
        .map_err(|error| Error::new("SPEECH_SOURCE", error.to_string()))?;
    let time = metadata
        .modified()
        .and_then(|stamp| {
            stamp
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(std::io::Error::other)
        })
        .map_err(|error| Error::new("SPEECH_SOURCE", error.to_string()))?;
    Ok(format!(
        "{}:{}:{}",
        asset.path.display(),
        metadata.len(),
        time.as_nanos()
    ))
}

pub(super) fn enqueue_corrected_cue(
    tx: &Connection,
    asset: &Asset,
    stream: usize,
    cue: &Word,
) -> Result<()> {
    let origin = asset.media.start_us.unwrap_or(0);
    let start = cue.start_us.saturating_sub(origin).max(0);
    let end = cue.end_us.saturating_sub(origin).max(0);
    if end <= start || end - start > JOINT_ALIGNMENT_MAX_US || units(&cue.text).is_none() {
        return Ok(());
    }
    let Ok(source) = source_key(asset) else {
        return Ok(());
    };
    initialize(tx)?;
    tx.execute(
        "INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues)
         VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(asset,stream,start_us,end_us,source,cues)
         DO UPDATE SET status='queued',error=NULL WHERE speech_chunks.status!='running'",
        params![
            asset.id,
            stream as i64,
            start,
            end,
            source,
            serde_json::to_string(&[cue])?
        ],
    )?;
    Ok(())
}

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(SCHEMA)?;
    db.execute_batch(PAUSES)?;
    Ok(())
}

pub(super) fn supersede_transcription(tx: &Connection, asset: &str, stream: usize) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='speech_chunks' AND type='table')",
        [],
        |row| row.get(0),
    )?;
    if exists {
        tx.execute(
            "UPDATE speech_chunks SET status='superseded',error=NULL WHERE asset=?1 AND stream=?2 AND cues='[]'",
            params![asset, stream as i64],
        )?;
    }
    Ok(())
}

impl Store {
    /// Configured providers, independent of project history and worker liveness.
    pub fn speech_models() -> Result<serde_json::Value> {
        let profiles = Profiles::load()?;
        Ok(serde_json::json!({
            "transcribe": profiles.transcribe.model,
            "align": profiles.align.model,
            "vad": profiles.vad.map(|p| p.model),
            "punctuate": profiles.punctuate.map(|p| p.model)
        }))
    }
}

pub(super) fn instance<'a>(
    worker: &'a mut Option<Worker>,
    profile: &crate::speech::Profile,
) -> Result<&'a mut Worker> {
    if worker.is_none() {
        *worker = Some(Worker::start(profile)?);
    }
    Ok(worker.as_mut().unwrap())
}

fn downsample(bytes: &[u8]) -> Vec<u8> {
    bytes
        .as_chunks::<24>()
        .0
        .iter()
        .flat_map(|frame| {
            let sum: f32 = frame
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(f32::from_le_bytes)
                .sum();
            let sample = ((sum / 6.0).clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            sample.to_le_bytes()
        })
        .collect::<Vec<_>>()
}

fn speech_audio(
    cache: &std::path::Path,
    asset: &Asset,
    stream: usize,
    range: std::ops::Range<u64>,
    cancelled: impl Fn() -> bool,
) -> Result<tempfile::NamedTempFile> {
    let _elapsed = timing::stage(timing::Stage::Prepare);
    let started = crate::speech::performance::start();
    let mut wav = crate::perf::timeline::audio("wav", "prepare", stream, range.clone());
    let error = |e: std::io::Error| Error::new("SPEECH_IO", e.to_string());
    let source_frames = wave::source_frames(asset)?;
    let start = wave::to_frame(range.start).min(source_frames);
    let end = wave::to_frame(range.end).min(source_frames);
    let samples = (end.saturating_sub(start) / 3) as usize;
    if samples == 0 {
        return Err(Error::new("SPEECH_DURATION", "语音区间没有可读采样。"));
    }
    let shared = proxy::slice(asset, stream, start, samples);
    if cancelled() {
        return Err(Error::new("SPEECH_CANCELLED", "语音任务已取消。"));
    }
    let mono = if let Some(bytes) = shared {
        crate::perf::timeline::reused(&mut wav);
        bytes
    } else {
        let pcm = {
            let _read = crate::perf::timeline::audio("pcm", "source_read", stream, range.clone());
            pcm_windows::read(cache, asset, stream, start, samples * 3, &cancelled)?
        };
        downsample(pcm.bytes())
    };
    let mut proxy = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile()
        .map_err(error)?;
    let bytes = (samples * 2) as u32;
    let file = proxy.as_file_mut();
    file.write_all(b"RIFF")
        .and_then(|_| file.write_all(&(36 + bytes).to_le_bytes()))
        .and_then(|_| {
            file.write_all(
                b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\x00\x7d\0\0\x02\0\x10\0data",
            )
        })
        .and_then(|_| file.write_all(&bytes.to_le_bytes()))
        .map_err(error)?;
    file.write_all(&mono)
        .and_then(|_| file.flush())
        .map_err(error)?;
    if let Some(started) = started {
        crate::speech::performance::prepared(proxy.path(), samples, started.elapsed());
        if crate::perf::scope::active() {
            crate::perf::scope::observe_pcm16(&mono);
            crate::perf::timeline::prepared(proxy.path(), range);
        }
    }
    Ok(proxy)
}

#[cfg(test)]
mod window_recovery_tests {
    use super::*;

    #[test]
    fn only_accepts_matching_word_boundaries_that_still_overlap_the_cue() {
        fn word(start: i64, end: i64) -> Word {
            Word {
                id: "cue".into(),
                text: "嗯".into(),
                start_us: start,
                end_us: end,
                character_timed: true,
            }
        }
        let cue = word(100_000, 200_000);
        assert!(same_alignment_windows(
            &cue,
            &[word(120_000, 240_000)],
            &[word(110_000, 260_000)]
        ));
        assert!(!same_alignment_windows(
            &cue,
            &[word(120_000, 240_000)],
            &[word(150_000, 271_000)]
        ));
        assert!(!same_alignment_windows(
            &cue,
            &[word(50_000, 90_000)],
            &[word(60_000, 90_000)]
        ));
        assert!(!same_alignment_windows(&cue, &[], &[]));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod repeat_decode_tests {
    use super::{AlignmentStatus, Asset, speech_audio};
    use std::{env, fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

    fn counted_tools(root: &Path) {
        // Resolve real tools through the production media-component lookup in an
        // isolated child. Neither the main test process nor user settings change.
        let components =
            root.join("Library/Application Support/com.podcasteditor.desktop/components");
        let tools = components.join("media-test");
        fs::create_dir_all(&tools).unwrap();
        fs::write(components.join("media.active"), b"media-test").unwrap();
        for name in ["LICENSE.md", "COPYING.LGPLv2.1"] {
            fs::write(tools.join(name), b"").unwrap();
        }
        let tool = |name: &str, contents: &str| {
            let file = tools.join(name);
            fs::write(&file, contents).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        };
        tool(
            "ffprobe",
            "#!/bin/sh\nexec \"${PODCAST_TEST_FFPROBE:-ffprobe}\" \"$@\"\n",
        );
        tool(
            "ffmpeg",
            r#"#!/bin/sh
src=0
pcm=0
prev=
for arg do
  if [ "$prev" = -i ]; then src=$((src + 1)); fi
  if [ "$prev" = -f ] && [ "$arg" = f32le ]; then pcm=1; fi
  prev=$arg
done
if [ "$src" -gt 0 ] && [ "$pcm" = 1 ]; then
  echo "$src" >> "$HOME/decode.log"
  if [ "$src" -gt 1 ] && [ -f "$HOME/reject-batch" ]; then exit 31; fi
fi
exec "${PODCAST_TEST_FFMPEG:-ffmpeg}" "$@"
"#,
        );
    }

    fn read_same_window(root: &Path) {
        let path = root.join("source.m4a");
        let asset = Asset {
            id: "synthetic".into(),
            media: crate::media::probe(&path).unwrap(),
            path,
            alignment_status: AlignmentStatus::Pending,
            aligned_streams: vec![],
        };
        let cache = crate::pcm_cache::directory(&root.join("test.podedit"));
        let stream = asset.media.primary_stream_index;
        assert_eq!(asset.track(stream).unwrap().codec.as_deref(), Some("aac"));
        assert!(
            !crate::pcm_cache::StreamingPcm::new(&cache, &asset, stream)
                .unwrap()
                .is_indexed()
        );
        let render = || {
            let wav =
                speech_audio(&cache, &asset, stream, 15_000_000..17_000_000, || false).unwrap();
            let bytes = fs::read(wav.path()).unwrap();
            assert_eq!(&bytes[..4], b"RIFF");
            assert_eq!(bytes.len(), 44 + 2 * 16_000 * 2);
            assert!(bytes[44..].iter().any(|&byte| byte != 0));
            bytes
        };
        let first = render();
        let log = root.join("decode.log");
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);
        let repeated = render();
        assert!(
            first == repeated,
            "the repeated WAV must match byte for byte"
        );
        eprintln!(
            "AAC/M4A, non-indexed, 15..17 s twice: two valid identical WAVs ({} bytes each)",
            first.len()
        );
        fs::write(root.join("windows.ok"), b"ok").unwrap();
    }

    #[test]
    fn indexed_speech_keeps_independent_seeks_in_one_process() {
        use crate::pcm_cache::{FRAME_BYTES, StreamingPcm};
        if let Some(home) = env::var_os("PODCAST_INDEXED_AUDIO_CHILD") {
            let root = Path::new(&home);
            let path = root.join("source.mkv");
            let asset = Asset {
                id: "synthetic".into(),
                media: crate::media::probe(&path).unwrap(),
                path,
                alignment_status: AlignmentStatus::Pending,
                aligned_streams: vec![],
            };
            let stream = 1;
            let start = 4 * 48000 + 1;
            let len = 10 * 48000;
            let mut reader = StreamingPcm::new(root, &asset, stream).unwrap();
            assert!(reader.is_indexed());
            let mut expected = vec![0; len * FRAME_BYTES as usize];
            reader.read(start, &mut expected, || false, |_| {}).unwrap();
            drop(reader);
            assert!(expected.iter().any(|b| *b != 0));
            let log = root.join("decode.log");
            let render = |name| {
                let raw =
                    super::pcm_windows::read(&root.join(name), &asset, stream, start, len, || {
                        false
                    })
                    .unwrap();
                assert!(
                    raw.bytes() == expected,
                    "independent start, stream and sample phase"
                );
            };
            fs::write(&log, b"").unwrap();
            render("cold");
            render("cold");
            assert_eq!(
                fs::read_to_string(&log).unwrap(),
                "3\n",
                "one launch for three cold blocks; zero when warm"
            );
            fs::write(&log, b"").unwrap();
            // The player starts the second block before switching to a
            // different clip. Speech reuses that same decode without relying
            // on another poll from the player.
            let shared = root.join("shared");
            let mut player = StreamingPcm::new(&shared, &asset, stream).unwrap();
            let mut speech = StreamingPcm::new(&shared, &asset, stream).unwrap();
            let mut buf = vec![0; 4096 * FRAME_BYTES as usize];
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let stop = || std::time::Instant::now() > limit;
            player.read(168000, &mut buf, stop, |_| {}).unwrap();
            speech.read_speech(start, &mut buf, stop).unwrap();
            assert!(buf == expected[..buf.len()]);
            assert_eq!(
                fs::read_to_string(&log).unwrap(),
                "1\n1\n",
                "one launch per block across both consumers"
            );
            fs::write(&log, b"").unwrap();
            fs::write(root.join("reject-batch"), b"").unwrap();
            render("retry");
            let attempts = fs::read_to_string(&log).unwrap();
            assert!(attempts.starts_with("3\n"));
            assert_eq!(attempts.lines().filter(|s| *s == "1").count(), 3);
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=442:sample_rate=48000:duration=19",
                    "-f",
                    "lavfi",
                    "-i",
                    "anoisesrc=r=48000:d=19:s=167",
                    "-map",
                    "0:a",
                    "-map",
                    "1:a",
                    "-c:a",
                    "aac",
                    "-output_ts_offset",
                    "2"
                ])
                .arg(root.join("source.mkv"))
                .status()
                .unwrap()
                .success()
        );
        counted_tools(root);
        let result = Command::new(env::current_exe().unwrap())
            .env("HOME", root)
            .env("TMPDIR", root)
            .env("PODCAST_INDEXED_AUDIO_CHILD", root)
            .args(["--exact", "project::speech_jobs::repeat_decode_tests::indexed_speech_keeps_independent_seeks_in_one_process", "--nocapture"])
            .status().unwrap();
        assert!(result.success());
    }

    #[test]
    fn covered_m4a_window_decodes_only_once() {
        if let Some(root) = env::var_os("PODCAST_PCM_RED_CHILD") {
            read_same_window(Path::new(&root));
            return;
        }
        // Synthesis runs before the counter exists, using the system encoder.
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let source = root.join("source.m4a");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=443:duration=180:sample_rate=48000",
                    "-ac",
                    "2",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "96k",
                ])
                .arg(&source)
                .status()
                .unwrap()
                .success()
        );

        counted_tools(root);
        let child = Command::new(env::current_exe().unwrap())
            .env("HOME", root)
            .env("TMPDIR", root)
            .env("PODCAST_PCM_RED_CHILD", root)
            .args([
                "--exact",
                "project::speech_jobs::repeat_decode_tests::covered_m4a_window_decodes_only_once",
                "--nocapture",
            ])
            .status()
            .unwrap();
        assert!(child.success());
        assert!(root.join("windows.ok").is_file());
        let launches = fs::read_to_string(root.join("decode.log"))
            .unwrap()
            .lines()
            .count();
        assert_eq!(
            launches, 1,
            "a fully covered repeat should not decode the source again"
        );
    }
}
