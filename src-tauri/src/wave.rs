use crate::{
    live::{Error, Result},
    media::Asset,
    pcm_cache::{self, FRAME_BYTES},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub const RATE: u64 = 48_000;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Range {
    pub start: u64,
    pub end: u64,
}

impl Range {
    pub(crate) fn intersect(self, other: Self) -> Option<Self> {
        let start = self.start.max(other.start);
        let end = self.end.min(other.end);
        (start < end).then_some(Self { start, end })
    }
    pub(crate) fn len(self) -> u64 {
        self.end - self.start
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Mute {
    pub source: Range,
    pub stream: usize,
    pub keep_streams: Vec<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Edit {
    pub kept: Vec<Range>,
    pub mutes: Vec<Mute>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub revision: u64,
    pub audio_revision: u64,
    pub sample_rate: u64,
    pub sample_count: u64,
    pub source_frames: u64,
    pub kept: Vec<Range>,
    pub mutes: Vec<Mute>,
    pub can_undo: bool,
    pub can_redo: bool,
}

pub(crate) fn to_frame(us: u64) -> u64 {
    ((u128::from(us) * u128::from(RATE) + 500_000) / 1_000_000) as u64
}

pub fn source_frames(asset: &Asset) -> Result<u64> {
    asset
        .media
        .duration_us
        .and_then(|value| u64::try_from(value).ok())
        .map(to_frame)
        .filter(|&frames| frames > 0)
        .ok_or_else(|| Error::new("MEDIA_DURATION_UNKNOWN", "需要可识别的素材时长。"))
}

impl Edit {
    pub fn original(asset: &Asset) -> Result<Self> {
        Ok(Self {
            kept: vec![Range {
                start: 0,
                end: source_frames(asset)?,
            }],
            mutes: vec![],
        })
    }
    #[expect(
        clippy::len_without_is_empty,
        reason = "len is the legacy frame-count API, not a collection interface"
    )]
    pub fn len(&self) -> u64 {
        self.kept.iter().map(|range| range.len()).sum()
    }

    fn validate_range(&self, start_us: u64, end_us: u64) -> Result<Range> {
        let selection = Range {
            start: to_frame(start_us),
            end: to_frame(end_us),
        };
        if selection.start >= selection.end || selection.end > self.len() {
            return Err(Error::new(
                "INVALID_WAVE_RANGE",
                "请选择剪后时间轴内的有效范围。",
            ));
        }
        Ok(selection)
    }

    pub(crate) fn move_range(
        &mut self,
        start_us: u64,
        end_us: u64,
        before_us: u64,
    ) -> Result<bool> {
        let selection = self.validate_range(start_us, end_us)?;
        let before = to_frame(before_us);
        let length = self.len();
        if before > length {
            return Err(Error::new("INVALID_WAVE_RANGE", "落点必须在剪后时间轴内。"));
        }
        if (selection.start..=selection.end).contains(&before) {
            return Ok(false);
        }
        let bounds = if before < selection.start {
            [
                (0, before),
                (selection.start, selection.end),
                (before, selection.start),
                (selection.end, length),
            ]
        } else {
            [
                (0, selection.start),
                (selection.end, before),
                (selection.start, selection.end),
                (before, length),
            ]
        };
        let mut parts: [Vec<Range>; 4] = Default::default();
        let mut cursor = 0;
        for span in &self.kept {
            let placed = Range {
                start: cursor,
                end: cursor + span.len(),
            };
            cursor = placed.end;
            for ((start, end), segment) in bounds.iter().copied().zip(parts.iter_mut()) {
                if let Some(hit) = placed.intersect(Range { start, end }) {
                    segment.push(Range {
                        start: span.start + hit.start - placed.start,
                        end: span.start + hit.end - placed.start,
                    });
                }
            }
        }
        self.kept = parts.into_iter().flatten().collect();
        Ok(true)
    }

    pub fn change(
        &mut self,
        asset: &Asset,
        start_us: u64,
        end_us: u64,
        stream: Option<usize>,
        mut keep_streams: Vec<usize>,
    ) -> Result<()> {
        let selection = self.validate_range(start_us, end_us)?;
        let mut position = 0;
        let mut kept = vec![];
        if let Some(stream) = stream {
            asset.track(stream)?;
            keep_streams.sort_unstable();
            keep_streams.dedup();
            for &keep in &keep_streams {
                let track = asset.track(keep)?;
                if keep == stream || keep == asset.media.primary_stream_index || track.is_mix() {
                    return Err(Error::new("INVALID_MIX", "请仅指定需要保留的其他独立轨。"));
                }
            }
        }
        for span in &self.kept {
            let timeline = Range {
                start: position,
                end: position + span.len(),
            };
            position = timeline.end;
            let Some(hit) = timeline.intersect(selection) else {
                kept.push(*span);
                continue;
            };
            let source = Range {
                start: span.start + hit.start - timeline.start,
                end: span.start + hit.end - timeline.start,
            };
            if let Some(stream) = stream {
                self.mutes.push(Mute {
                    source,
                    stream,
                    keep_streams: keep_streams.clone(),
                });
            } else {
                if span.start < source.start {
                    kept.push(Range {
                        start: span.start,
                        end: source.start,
                    });
                }
                if source.end < span.end {
                    kept.push(Range {
                        start: source.end,
                        end: span.end,
                    });
                }
            }
        }
        if stream.is_none() {
            self.kept = kept;
        }
        Ok(())
    }

    pub fn delete_source(&mut self, ranges: impl IntoIterator<Item = (u64, u64)>) -> Result<()> {
        let prior = self.len();
        for (start, end) in ranges {
            let cut = Range {
                start: to_frame(start),
                end: to_frame(end),
            };
            if cut.start >= cut.end {
                return Err(Error::new(
                    "INVALID_WAVE_RANGE",
                    "选中的文字没有可剪掉的采样。",
                ));
            }
            self.kept = self
                .kept
                .iter()
                .flat_map(|span| {
                    let mut pieces = [None, None];
                    if let Some(hit) = span.intersect(cut) {
                        if span.start < hit.start {
                            pieces[0] = Some(Range {
                                start: span.start,
                                end: hit.start,
                            });
                        }
                        if hit.end < span.end {
                            pieces[1] = Some(Range {
                                start: hit.end,
                                end: span.end,
                            });
                        }
                    } else {
                        pieces[0] = Some(*span);
                    }
                    pieces.into_iter().flatten()
                })
                .collect();
        }
        if self.len() == prior {
            return Err(Error::new("RANGE_DELETED", "这些文字的音频已经删掉。"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod reorder_tests {
    use super::*;

    #[test]
    fn moving_kept_audio_preserves_frame_counts_and_respects_existing_cuts() {
        let mut edit = Edit {
            kept: vec![
                Range { start: 0, end: 48 },
                Range {
                    start: 96,
                    end: 240,
                },
            ],
            mutes: vec![],
        };
        assert!(edit.move_range(500, 2000, 4000).unwrap());
        assert_eq!(
            edit.kept,
            vec![
                Range { start: 0, end: 24 },
                Range {
                    start: 144,
                    end: 240
                },
                Range { start: 24, end: 48 },
                Range {
                    start: 96,
                    end: 144
                }
            ]
        );
        assert_eq!(edit.len(), 192);
        assert!(!edit.move_range(500, 2000, 1000).unwrap());
    }
}

pub(crate) fn route_parts(
    asset_index: usize,
    asset: &Asset,
    requested: Option<usize>,
    source: Range,
    mutes: &[Mute],
) -> Vec<RenderPart> {
    let mut parts = Vec::new();
    let mut edges = vec![source.start, source.end];
    for mute in mutes {
        if let Some(overlap) = source.intersect(mute.source) {
            edges.extend([overlap.start, overlap.end]);
        }
    }
    edges.sort_unstable();
    edges.dedup();
    for edge in edges.windows(2) {
        let active: Vec<_> = mutes
            .iter()
            .filter(|mute| mute.source.start <= edge[0] && edge[0] < mute.source.end)
            .collect();
        let base = requested.unwrap_or(asset.media.primary_stream_index);
        let streams = if requested.is_none() {
            active
                .iter()
                .rev()
                .find(|mute| !mute.keep_streams.is_empty())
                .map(|mute| mute.keep_streams.clone())
                .unwrap_or_else(|| vec![base])
        } else {
            vec![base]
        };
        parts.push((
            asset_index,
            Range {
                start: edge[0],
                end: edge[1],
            },
            streams
                .into_iter()
                .filter(|stream| !active.iter().any(|mute| mute.stream == *stream))
                .collect(),
        ));
    }
    parts
}

pub(crate) fn merge_ranges(ranges: impl Iterator<Item = Range>) -> Vec<Range> {
    let mut merged: Vec<Range> = Vec::new();
    for range in ranges {
        if let Some(last) = merged.last_mut().filter(|last| last.end >= range.start) {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheView {
    pub revision: u64,
    pub sample_rate: u64,
    pub ready: Vec<Range>,
}

pub(crate) fn cache_view(plan: &PlaybackPlan) -> Result<CacheView> {
    let source_ranges = pcm_cache::ready_for(
        &plan.cache_root,
        plan.parts.iter().flat_map(|(index, _, streams)| {
            streams
                .iter()
                .map(move |&stream| ((*index, stream), &plan.assets[*index], stream))
        }),
    )?;
    let mut position = plan.range.start;
    let mut ready = Vec::new();
    for (asset_index, range, streams) in &plan.parts {
        let mut part_ready = vec![*range];
        for &stream in streams {
            let coverage = &source_ranges[&(*asset_index, stream)];
            part_ready = part_ready
                .into_iter()
                .flat_map(|range| {
                    let first = coverage.partition_point(|cached| cached.end <= range.start);
                    coverage[first..]
                        .iter()
                        .take_while(move |cached| cached.start < range.end)
                        .filter_map(move |cached| range.intersect(*cached))
                })
                .collect();
        }
        ready.extend(part_ready.into_iter().map(|r| Range {
            start: position + r.start - range.start,
            end: position + r.end - range.start,
        }));
        position += range.len();
    }
    Ok(CacheView {
        revision: plan.revision,
        sample_rate: RATE,
        ready: merge_ranges(ready.into_iter()),
    })
}

pub(crate) fn render_wav(plan: &PlaybackPlan, output: &Path, prefer_indexed: bool) -> Result<u64> {
    if output.exists() {
        return Err(Error::new(
            "OUTPUT_EXISTS",
            "输出文件已经存在，请选择另一个路径。",
        ));
    }
    let mut needed = BTreeMap::<RenderStream, u64>::new();
    for (asset, span, streams) in &plan.parts {
        for &stream in streams {
            let end = needed.entry((*asset, stream)).or_default();
            *end = (*end).max(span.end);
        }
    }
    let mut readers = BTreeMap::new();
    let mut seek_readers = BTreeMap::new();
    for ((asset, stream), end) in needed {
        let source = &plan.assets[asset];
        let seek = prefer_indexed
            .then(|| pcm_cache::StreamingPcm::new(&plan.cache_root, source, stream))
            .transpose()?;
        match seek {
            Some(reader) if reader.is_indexed() => {
                seek_readers.insert((asset, stream), reader);
            }
            _ => {
                let (file, _) = pcm_cache::open(&plan.cache_root, source, stream, end)?;
                readers.insert((asset, stream), file);
            }
        }
    }

    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let result = tempfile::NamedTempFile::new_in(parent).map_err(output_error)?;
    let mut args: Vec<&OsStr> = [
        "-v",
        "error",
        "-y",
        "-protocol_whitelist",
        "file,pipe",
        "-f",
        "f32le",
        "-ar",
        "48000",
        "-ac",
        "2",
        "-i",
        "pipe:0",
        "-c:a",
        "pcm_s16le",
        "-rf64",
        "auto",
        "-f",
        "wav",
    ]
    .map(OsStr::new)
    .to_vec();
    args.push(result.path().as_os_str());
    crate::media::ffmpeg::encode_pcm(&args, |sink| {
        render_pcm(
            &plan.parts,
            |stream, start, block| {
                if let Some(reader) = seek_readers.get_mut(&stream) {
                    return reader.read(start, block, || false, |_| {});
                }
                let file = &mut readers.get_mut(&stream).unwrap().file;
                file.seek(SeekFrom::Start(start * FRAME_BYTES))
                    .map_err(output_error)?;
                file.read_exact(block).map_err(output_error)
            },
            |block| sink.write_all(block).map_err(output_error),
        )
    })?;
    result.persist_noclobber(output).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            Error::new("OUTPUT_EXISTS", "输出文件已经存在，请选择另一个路径。")
        } else {
            output_error(error.error)
        }
    })?;
    Ok(plan.range.len())
}

fn output_error(error: std::io::Error) -> Error {
    Error::new("OUTPUT_IO", error.to_string())
}

pub(crate) type RenderPart = (usize, Range, Vec<usize>);
pub(crate) type RenderStream = (usize, usize);

pub(crate) struct PlaybackPlan {
    pub cache_root: std::path::PathBuf,
    pub assets: Vec<Asset>,
    pub revision: u64,
    pub range: Range,
    pub parts: Vec<RenderPart>,
}

pub(crate) fn render_pcm(
    parts: &[RenderPart],
    mut read: impl FnMut(RenderStream, u64, &mut [u8]) -> Result<()>,
    mut write: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    const BLOCK_FRAMES: u64 = 4096;
    let mut block = vec![0u8; (BLOCK_FRAMES * FRAME_BYTES) as usize];
    let mut mix = vec![0f32; (BLOCK_FRAMES * 2) as usize];
    for (asset, span, streams) in parts {
        let mut start = span.start;
        while start < span.end {
            let frames = (span.end - start).min(BLOCK_FRAMES);
            let block = &mut block[..(frames * FRAME_BYTES) as usize];
            match streams.as_slice() {
                [] => block.fill(0),
                [stream] => read((*asset, *stream), start, block)?,
                _ => {
                    let mix = &mut mix[..(frames * 2) as usize];
                    mix.fill(0.0);
                    for stream in streams {
                        read((*asset, *stream), start, block)?;
                        for (sample, bytes) in mix.iter_mut().zip(block.as_chunks::<4>().0) {
                            *sample += f32::from_le_bytes(*bytes);
                        }
                    }
                    for (bytes, sample) in block.as_chunks_mut::<4>().0.iter_mut().zip(mix) {
                        bytes.copy_from_slice(&sample.to_le_bytes());
                    }
                }
            }
            write(block)?;
            start += frames;
        }
    }
    Ok(())
}

#[cfg(test)]
mod coverage_tests;
