pub(crate) mod ffmpeg;

use crate::live::{Error, Mark, Result};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: String,
    pub path: PathBuf,
    pub alignment_status: AlignmentStatus,
    #[serde(default)]
    pub aligned_streams: Vec<usize>,
    pub media: MediaInfo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentStatus {
    Pending,
    Partial,
    Ready,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    pub start_us: Option<i64>,
    pub duration_us: Option<i64>,
    pub primary_stream_index: usize,
    pub tracks: Vec<AudioTrack>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrack {
    pub stream_index: usize,
    pub title: Option<String>,
    pub codec: Option<String>,
    pub channels: Option<u16>,
    pub sample_rate: Option<u32>,
    pub start_us: Option<i64>,
    #[serde(default)]
    pub start_pts: Option<i64>,
    #[serde(default)]
    pub time_base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flac_block_size: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aac_lc_1024: Option<bool>,
    pub duration_us: Option<i64>,
    pub is_default: bool,
    #[serde(default)]
    pub role: TrackRole,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackRole {
    Mix,
    Isolated,
    #[default]
    Unknown,
}

impl AudioTrack {
    pub(crate) fn is_mix(&self) -> bool {
        self.role == TrackRole::Mix || role_from_title(self.title.as_deref()) == TrackRole::Mix
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackDocument {
    pub words: Vec<Word>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emotions: Vec<crate::speech::SourceEmotion>,
    #[serde(default)]
    pub marks: Vec<Mark>,
    #[serde(default)]
    pub outline: Vec<OutlineEntry>,
    #[serde(default, skip_deserializing, skip_serializing_if = "Vec::is_empty")]
    pub structure: Vec<StructureEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureEntry {
    pub word_id: String,
    #[serde(flatten)]
    pub kind: StructureKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StructureKind {
    Heading { level: u8, title: String },
    Paragraph,
    Join,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Word {
    pub id: String,
    pub text: String,
    pub start_us: i64,
    pub end_us: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub character_timed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineEntry {
    pub id: String,
    pub label: String,
    pub first_word_id: String,
    pub last_word_id: String,
}

pub(crate) fn read_track_srt(input: &Path, origin: i64) -> Result<TrackDocument> {
    use subtp::srt::{SrtTimestamp, SubRip};
    let source = std::fs::read_to_string(input)
        .map_err(|error| Error::new("SUBTITLE_IO", format!("无法读取 UTF-8 字幕：{error}")))?;
    let normalized = source
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let parsed = SubRip::parse(&format!("{}\n", normalized.trim()))
        .map_err(|error| Error::new("INVALID_SUBTITLE", format!("无法解析 SRT：{error:?}")))?;
    if parsed.subtitles.is_empty() {
        return Err(Error::new("INVALID_SUBTITLE", "SRT 没有字幕条目。"));
    }
    let micros = |time: SrtTimestamp| -> Result<i64> {
        let seconds =
            i64::from(time.hours) * 3600 + i64::from(time.minutes) * 60 + i64::from(time.seconds);
        let elapsed = seconds * 1_000_000 + i64::from(time.milliseconds) * 1000;
        origin
            .checked_add(elapsed)
            .ok_or_else(|| Error::new("INVALID_SUBTITLE", "字幕时间超出支持范围。"))
    };
    let words = parsed
        .subtitles
        .into_iter()
        .enumerate()
        .map(|(index, cue)| {
            Ok(Word {
                id: format!("cue-{}", index + 1),
                text: cue.text.join(" ").trim().to_owned(),
                start_us: micros(cue.start)?,
                end_us: micros(cue.end)?,
                character_timed: false,
            })
        })
        .collect::<Result<_>>()?;
    Ok(TrackDocument {
        words,
        emotions: vec![],
        marks: Vec::new(),
        outline: Vec::new(),
        structure: Vec::new(),
    })
}

impl Asset {
    pub(crate) fn track(&self, stream: usize) -> Result<&AudioTrack> {
        self.media
            .tracks
            .iter()
            .find(|track| track.stream_index == stream)
            .ok_or_else(|| Error::new("UNKNOWN_AUDIO_TRACK", "指定流编号不是此素材的音轨。"))
    }

    pub(crate) fn validate_document(&self, stream: usize, document: &TrackDocument) -> Result<()> {
        use std::collections::{HashMap, HashSet};
        let track = self.track(stream)?;
        let start = track.start_us.or(self.media.start_us).unwrap_or(0);
        let end = track
            .duration_us
            .and_then(|length| start.checked_add(length))
            .or_else(|| {
                self.media
                    .duration_us
                    .and_then(|length| self.media.start_us.unwrap_or(0).checked_add(length))
            });
        let invalid = |message| Error::new("INVALID_TRACK_DOCUMENT", message);
        let mut prior_end = start;
        let mut positions = HashMap::new();
        for (position, word) in document.words.iter().enumerate() {
            if word.id.trim().is_empty()
                || word.text.trim().is_empty()
                || word.start_us < prior_end
                || word.end_us <= word.start_us
                || end.is_some_and(|limit| word.end_us > limit)
                || positions.insert(word.id.as_str(), position).is_some()
            {
                return Err(invalid("字的 ID、顺序或时间范围无效。"));
            }
            prior_end = word.end_us;
        }
        let mut prior_end = start;
        let mut annotation_ids = HashSet::new();
        for note in &document.emotions {
            if note.stream != stream
                || note.start_us < prior_end
                || note.end_us <= note.start_us
                || end.is_some_and(|limit| note.end_us > limit)
                || note.id.is_empty()
                || !annotation_ids.insert(note.id.as_str())
            {
                return Err(invalid("情绪标注的音轨、顺序或时间范围无效。"));
            }
            prior_end = note.end_us;
        }
        let mut mark_ids = HashSet::new();
        if document.marks.iter().any(|mark| {
            mark.id.trim().is_empty()
                || !mark_ids.insert(mark.id.as_str())
                || mark.anchor.scope != "source"
                || mark.anchor.ids.is_empty()
                || mark
                    .anchor
                    .ids
                    .iter()
                    .any(|id| !positions.contains_key(id.as_str()))
        }) {
            return Err(invalid("标记必须使用该轨内有效的字 ID。"));
        }
        let mut outline_ids = HashSet::new();
        if document.outline.iter().any(|item| {
            item.id.trim().is_empty() || item.label.trim().is_empty() || !outline_ids.insert(item.id.as_str()) ||
                !matches!((positions.get(item.first_word_id.as_str()), positions.get(item.last_word_id.as_str())),
                    (Some(first), Some(last)) if first <= last)
        }) {
            return Err(invalid("大纲的文字范围无效。"));
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
    #[serde(default)]
    format: Timing,
}

#[derive(Default, Deserialize)]
struct Timing {
    start_time: Option<String>,
    duration: Option<String>,
    format_name: Option<String>,
}

#[derive(Deserialize)]
struct Stream {
    index: usize,
    codec_name: Option<String>,
    channels: Option<u16>,
    sample_rate: Option<String>,
    start_pts: Option<i64>,
    time_base: Option<String>,
    extradata: Option<String>,
    #[serde(flatten)]
    timing: Timing,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    tags: Tags,
}

#[derive(Default, Deserialize)]
struct Disposition {
    #[serde(default)]
    default: u8,
}

#[derive(Default, Deserialize)]
struct Tags {
    #[serde(alias = "TITLE")]
    title: Option<String>,
}

fn microseconds(value: Option<String>) -> Option<i64> {
    let seconds = value?.parse::<f64>().ok()?;
    let micros = seconds * 1_000_000.0;
    (micros.is_finite() && micros >= i64::MIN as f64 && micros < i64::MAX as f64)
        .then(|| micros.round() as i64)
}

fn role_from_title(title: Option<&str>) -> TrackRole {
    let name = title.unwrap_or_default().trim().to_lowercase();
    if ["合并", "合成", "混音"]
        .iter()
        .any(|label| name.contains(label))
        || matches!(name.as_str(), "mix" | "mixed" | "mixdown")
    {
        TrackRole::Mix
    } else if matches!(
        name.as_str(),
        "isolated" | "主持人" | "嘉宾" | "自己" | "对方"
    ) {
        TrackRole::Isolated
    } else {
        TrackRole::Unknown
    }
}

pub(crate) fn flac_block_size(dump: &str) -> Option<u16> {
    let (_, words) = dump.lines().find_map(|line| line.split_once("00000000:"))?;
    let mut words = words.split_whitespace();
    let minimum = u16::from_str_radix(words.next()?, 16).ok()?;
    let maximum = u16::from_str_radix(words.next()?, 16).ok()?;
    (minimum == maximum && minimum > 0).then_some(minimum)
}

fn aac_lc_1024(dump: &str) -> Option<bool> {
    let (_, words) = dump.lines().find_map(|line| line.split_once("00000000:"))?;
    let config = u16::from_str_radix(words.split_whitespace().next()?, 16).ok()?;
    let object = config >> 11;
    let rate_index = (config >> 7) & 0x0f;
    let channels = (config >> 3) & 0x0f;
    Some(object == 2 && rate_index == 3 && (1..=7).contains(&channels) && config & 4 == 0)
}

fn choose_track(tracks: &[AudioTrack]) -> Option<usize> {
    tracks
        .iter()
        .find(|track| track.is_mix())
        .or_else(|| tracks.iter().find(|track| track.is_default))
        .or_else(|| tracks.first())
        .map(|track| track.stream_index)
}

pub fn probe(path: &Path) -> Result<MediaInfo> {
    if !path.is_file() {
        return Err(Error::new("MEDIA_NOT_FOUND", "找不到指定的本地媒体文件。"));
    }
    let mut args = [
        "-v", "error", "-protocol_whitelist", "file,pipe", "-select_streams", "a",
        "-show_entries", "format=format_name,start_time,duration:stream=index,codec_name,channels,sample_rate,start_time,start_pts,time_base,extradata,duration:stream_disposition=default:stream_tags=title",
        "-show_data", "-of", "json", "-i",
    ].map(OsStr::new).to_vec();
    args.push(path.as_os_str());
    let output = ffmpeg::run("ffprobe", &args)?;
    let probe: Probe = serde_json::from_slice(&output.stdout)
        .map_err(|_| Error::new("MEDIA_PROBE_FAILED", "无法读取媒体音轨信息。"))?;
    let tracks: Vec<_> = probe
        .streams
        .into_iter()
        .map(|stream| AudioTrack {
            flac_block_size: (stream.codec_name.as_deref() == Some("flac"))
                .then(|| stream.extradata.as_deref().and_then(flac_block_size))
                .flatten(),
            aac_lc_1024: (stream.codec_name.as_deref() == Some("aac"))
                .then(|| stream.extradata.as_deref().and_then(aac_lc_1024))
                .flatten(),
            role: role_from_title(stream.tags.title.as_deref()),
            stream_index: stream.index,
            title: stream.tags.title,
            codec: stream.codec_name,
            channels: stream.channels,
            sample_rate: stream.sample_rate.and_then(|value| value.parse().ok()),
            start_us: microseconds(stream.timing.start_time),
            start_pts: stream.start_pts,
            time_base: stream.time_base,
            duration_us: microseconds(stream.timing.duration),
            is_default: stream.disposition.default == 1,
        })
        .collect();
    let primary_stream_index = choose_track(&tracks)
        .ok_or_else(|| Error::new("MEDIA_NO_AUDIO", "媒体文件没有音轨，请选择包含录音的文件。"))?;
    let start_us = microseconds(probe.format.start_time);
    let mut duration_us = microseconds(probe.format.duration);
    // Matroska Segment Duration can include the leading time from segment zero
    // to the first packet. Our source clock begins at the first container PTS.
    if probe
        .format
        .format_name
        .as_deref()
        .is_some_and(|format| format.split(',').any(|name| name == "matroska"))
    {
        duration_us = duration_us
            .and_then(|end| end.checked_sub(start_us.unwrap_or(0).max(0)))
            .filter(|&length| length > 0);
    }
    Ok(MediaInfo {
        start_us,
        duration_us,
        primary_stream_index,
        tracks,
    })
}

pub const PREVIEW_RATE: u64 = 24_000;

pub fn preview(asset: &Asset, stream: usize, start_us: u64, end_us: u64) -> Result<(Vec<u8>, u64)> {
    asset.track(stream)?;
    if end_us <= start_us
        || end_us - start_us > 20_000_000
        || end_us > (i64::MAX as u64) / PREVIEW_RATE
        || asset
            .media
            .duration_us
            .is_some_and(|duration| u64::try_from(duration).is_ok_and(|duration| end_us > duration))
    {
        return Err(Error::new(
            "INVALID_PREVIEW_RANGE",
            "请选择素材范围内、最多 20 秒的试听区间。",
        ));
    }
    let first = (start_us * PREVIEW_RATE + 500_000) / 1_000_000;
    let last = (end_us * PREVIEW_RATE + 500_000) / 1_000_000;
    let count = last - first;
    if count == 0 {
        return Err(Error::new(
            "INVALID_PREVIEW_RANGE",
            "试听区间短于一个采样。",
        ));
    }
    let filter = format!(
        "aresample={PREVIEW_RATE}:async=1:first_pts=0,atrim=start_sample={first}:end_sample={last},asetpts=PTS-STARTPTS,apad=whole_len={count},atrim=end_sample={count}"
    );
    let track = format!("0:{stream}");
    let file = tempfile::NamedTempFile::new()
        .map_err(|error| Error::new("MEDIA_IO", error.to_string()))?;
    let args = [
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
        OsStr::new(&track),
        OsStr::new("-af"),
        OsStr::new(&filter),
        OsStr::new("-ac"),
        OsStr::new("2"),
        OsStr::new("-c:a"),
        OsStr::new("pcm_s16le"),
        OsStr::new("-f"),
        OsStr::new("wav"),
        file.path().as_os_str(),
    ];
    ffmpeg::run("ffmpeg", &args)?;
    let data =
        std::fs::read(file.path()).map_err(|error| Error::new("MEDIA_IO", error.to_string()))?;
    Ok((data, count))
}

pub(crate) const WAVEFORM_BUCKETS: usize = 960;

/// Fixed-size preview envelope from the same normalized source clock as track audition.
pub fn waveform(asset: &Asset, stream: usize) -> Result<Vec<f32>> {
    waveform_until(asset, stream, &|| Ok(()))
}

pub(crate) fn waveform_until(
    asset: &Asset,
    stream: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<Vec<f32>> {
    asset.track(stream)?;
    const RATE: i64 = 4000;
    const BUCKETS: usize = WAVEFORM_BUCKETS;
    let duration = asset
        .media
        .duration_us
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            Error::new(
                "MEDIA_DURATION_UNKNOWN",
                "这个素材的时长未知，暂时无法显示波形。",
            )
        })?;
    let frames = (i128::from(duration) * i128::from(RATE) + 999_999) / 1_000_000;
    let frames = usize::try_from(frames)
        .map_err(|_| Error::new("INVALID_PREVIEW_RANGE", "素材超出波形可表示的长度。"))?;
    let filter = format!("aresample={RATE}:async=1:first_pts=0,atrim=end_sample={frames}");
    let stream = format!("0:{stream}");
    ffmpeg::decode_pcm(
        &[
            OsStr::new("-nostdin"),
            OsStr::new("-v"),
            OsStr::new("error"),
            OsStr::new("-filter_threads"),
            OsStr::new("1"),
            OsStr::new("-threads"),
            OsStr::new("1"),
            OsStr::new("-protocol_whitelist"),
            OsStr::new("file,pipe"),
            OsStr::new("-copyts"),
            OsStr::new("-start_at_zero"),
            OsStr::new("-i"),
            asset.path.as_os_str(),
            OsStr::new("-map"),
            OsStr::new(&stream),
            OsStr::new("-af"),
            OsStr::new(&filter),
            OsStr::new("-ac"),
            OsStr::new("1"),
            OsStr::new("-f"),
            OsStr::new("s16le"),
            OsStr::new("pipe:1"),
        ],
        |reader| {
            let mut chunk = [0_u8; 16385];
            let mut carried = 0;
            let mut peaks = vec![0_f32; BUCKETS];
            let mut index = 0_usize;
            loop {
                check()?;
                let read = match reader.read(&mut chunk[carried..]) {
                    Ok(0) => break,
                    Ok(read) => read,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(Error::new("MEDIA_IO", error.to_string())),
                };
                let available = read + carried;
                let complete = available & !1;
                for pair in chunk[..complete].as_chunks::<2>().0 {
                    if index < frames {
                        let bucket = (index as u128 * BUCKETS as u128 / frames as u128) as usize;
                        let value =
                            i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs() as f32 / 32768.0;
                        peaks[bucket] = peaks[bucket].max(value);
                    }
                    index += 1;
                }
                carried = available - complete;
                if carried != 0 {
                    chunk[0] = chunk[complete];
                }
            }
            if carried != 0 {
                return Err(Error::new("MEDIA_IO", "波形数据末尾不完整。"));
            }
            Ok(peaks)
        },
    )
}
