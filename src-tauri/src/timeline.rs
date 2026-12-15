mod move_trace;

pub(crate) use move_trace::{RestorePortion, TraceView};

use crate::{
    live::{Error, Result, Snapshot},
    media::{Asset, StructureKind, TrackRole, Word},
    wave::{self, Edit, Mute, PlaybackPlan, Range},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::PathBuf,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub source_id: String,
    pub source_start_frame: u64,
    pub source_end_frame: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<usize>,
}

impl Clip {
    fn source(&self) -> Range {
        Range {
            start: self.source_start_frame,
            end: self.source_end_frame,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sequence {
    pub clips: Vec<Clip>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mutes: Vec<Mute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mute_roots: Option<BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    lineage: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) structure: BTreeMap<String, StructureAnchor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) edit_traces: Vec<EditTrace>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EditTrace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    pub frame: u64,
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    movement: Option<move_trace::Movement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deletion: Option<move_trace::Movement>,
}

#[derive(Default)]
pub(crate) struct TraceText {
    pub(crate) text: String,
    pub(crate) partial: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StructureAnchor {
    pub source_frame: u64,
    pub kind: StructureKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextTarget {
    pub clip_id: String,
    pub word_id: String,
    pub expected_start_frame: Option<u64>,
    pub expected_end_frame: Option<u64>,
}

pub const MAIN_SEQUENCE_ID: &str = "main";

pub(crate) fn word_occurrence_id(clip_id: &str, word_id: &str) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity((clip_id.len() + word_id.len()) * 2 + 1);
    for (index, part) in [clip_id, word_id].into_iter().enumerate() {
        if index > 0 {
            result.push('-');
        }
        for byte in part.bytes() {
            write!(result, "{byte:02x}").expect("writing to String succeeds");
        }
    }
    result
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum EditCommand {
    InsertAsset {
        asset_id: String,
        at_frame: u64,
        stream: Option<usize>,
    },
    MoveClip {
        clip_id: String,
        before_id: Option<String>,
    },
    DeleteRanges {
        ranges: Vec<Range>,
    },
    MoveRange {
        start: u64,
        end: u64,
        before: u64,
    },
    RestoreMove {
        move_id: String,
    },
    RestoreDelete {
        delete_id: String,
        #[serde(default)]
        selection: Option<Range>,
    },
    AddMark {
        targets: Vec<TextTarget>,
        kind: String,
        origin: String,
        #[serde(default)]
        note: String,
    },
    SetStructure {
        target: TextTarget,
        structure: StructureKind,
        #[serde(default)]
        summary: Option<String>,
    },
    ChangeMark {
        key: String,
        kind: Option<String>,
        note: Option<String>,
        remove: bool,
    },
    CorrectText {
        target: TextTarget,
        through: Option<TextTarget>,
        expected: String,
        text: String,
    },
}

impl Sequence {
    pub(crate) fn same_audio(&self, other: &Self) -> bool {
        self.clips == other.clips
            && self.mutes == other.mutes
            && (self.mutes.is_empty()
                || self.mute_roots == other.mute_roots
                    && (self.mute_roots.is_none() || self.lineage == other.lineage))
    }

    pub(crate) fn reverse_change(&self, expected: &Self, desired: &Self) -> Result<Self> {
        let conflict = || {
            Error::new(
                "UNDO_CONFLICT",
                "这次操作涉及的内容随后也被修改了，无法安全撤销。当前工程没有改动。",
            )
        };
        let mut next = self.clone();
        if expected.clips != desired.clips {
            let prefix = expected
                .clips
                .iter()
                .zip(&desired.clips)
                .take_while(|(a, b)| a == b)
                .count();
            let suffix = expected.clips[prefix..]
                .iter()
                .rev()
                .zip(desired.clips[prefix..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let from = &expected.clips[prefix..expected.clips.len() - suffix];
            let to = &desired.clips[prefix..desired.clips.len() - suffix];
            let locate = |id: &str| self.clips.iter().position(|clip| clip.id == id);
            let at = if let Some(first) = from.first() {
                locate(&first.id).ok_or_else(conflict)?
            } else {
                let after = expected
                    .clips
                    .get(prefix)
                    .map(|clip| locate(&clip.id).ok_or_else(conflict))
                    .transpose()?
                    .unwrap_or(self.clips.len());
                let before = prefix
                    .checked_sub(1)
                    .map(|index| {
                        locate(&expected.clips[index].id)
                            .map(|index| index + 1)
                            .ok_or_else(conflict)
                    })
                    .transpose()?
                    .unwrap_or(0);
                if before != after {
                    return Err(conflict());
                }
                after
            };
            if self.clips.get(at..at + from.len()) != Some(from) {
                return Err(conflict());
            }
            next.clips.splice(at..at + from.len(), to.iter().cloned());
            let mut ids = HashSet::new();
            if !next.clips.iter().all(|clip| ids.insert(&clip.id)) {
                return Err(conflict());
            }
        }
        if expected.mutes != desired.mutes {
            if self.mutes != expected.mutes {
                return Err(conflict());
            }
            next.mutes.clone_from(&desired.mutes);
        }
        if expected.mute_roots != desired.mute_roots {
            if self.mute_roots != expected.mute_roots {
                return Err(conflict());
            }
            next.mute_roots.clone_from(&desired.mute_roots);
        }
        let keys: HashSet<_> = expected
            .lineage
            .keys()
            .chain(desired.lineage.keys())
            .collect();
        for key in keys {
            let prior = expected.lineage.get(key);
            let restored = desired.lineage.get(key);
            if prior == restored {
                continue;
            }
            if self.lineage.get(key) != prior {
                return Err(conflict());
            }
            match restored {
                Some(value) => {
                    next.lineage.insert(key.clone(), value.clone());
                }
                None => {
                    next.lineage.remove(key);
                }
            }
        }
        let keys: HashSet<_> = expected
            .structure
            .keys()
            .chain(desired.structure.keys())
            .collect();
        for key in keys {
            let prior = expected.structure.get(key);
            let restored = desired.structure.get(key);
            if prior == restored {
                continue;
            }
            if self.structure.get(key) != prior {
                return Err(conflict());
            }
            match restored {
                Some(entry) => {
                    next.structure.insert(key.clone(), entry.clone());
                }
                None => {
                    next.structure.remove(key);
                }
            }
        }
        if expected.edit_traces != desired.edit_traces {
            if self.edit_traces != expected.edit_traces {
                return Err(conflict());
            }
            next.edit_traces.clone_from(&desired.edit_traces);
        }
        Ok(next)
    }

    /// The old single-asset editing surface still expresses deletes in its
    /// asset's ordered source ranges. Reuse surviving clip IDs across such edits.
    pub(crate) fn reconcile_asset(id: &str, old: Option<&Self>, edit: Edit) -> Self {
        let mut previous: Vec<_> = old
            .into_iter()
            .flat_map(|sequence| &sequence.clips)
            .collect();
        previous.sort_unstable_by_key(|clip| clip.source_start_frame);
        let mut inherited = HashSet::new();
        let clips = edit
            .kept
            .into_iter()
            .map(|range| {
                let prior = previous.partition_point(|clip| clip.source_end_frame <= range.start);
                let previous_clip = previous
                    .get(prior)
                    .filter(|clip| clip.source().intersect(range).is_some());
                let identity = match previous_clip {
                    Some(clip) if inherited.insert(prior) => clip.id.clone(),
                    _ => format!("{id}:{}", range.start),
                };
                Clip {
                    id: identity,
                    source_id: id.to_owned(),
                    source_start_frame: range.start,
                    source_end_frame: range.end,
                    stream: None,
                }
            })
            .collect();
        Self {
            clips,
            mutes: edit.mutes,
            ..Self::default()
        }
    }

    pub(crate) fn as_asset_edit(&self) -> Edit {
        Edit {
            kept: self.clips.iter().map(Clip::source).collect(),
            mutes: self.mutes.clone(),
        }
    }

    pub(crate) fn compose(clips: Vec<Clip>, assets: &[Asset]) -> Result<Self> {
        let mut seen = HashSet::new();
        let mut total = 0_u64;
        for clip in &clips {
            let asset = find_asset(assets, &clip.source_id)?;
            if let Some(stream) = clip.stream {
                asset.track(stream)?;
            }
            if clip.id.trim().is_empty()
                || !seen.insert(&clip.id)
                || clip.source_start_frame >= clip.source_end_frame
                || clip.source_end_frame > wave::source_frames(asset)?
            {
                return Err(Error::new(
                    "INVALID_TIMELINE",
                    "片段 ID 必须唯一，源范围必须在素材内。",
                ));
            }
            total = total
                .checked_add(clip.source().len())
                .ok_or_else(|| Error::new("INVALID_TIMELINE", "工程帧数超出范围。"))?;
        }
        Ok(Self {
            clips,
            ..Self::default()
        })
    }

    pub(crate) fn insert_asset(
        &mut self,
        asset: &Asset,
        at: u64,
        revision: u64,
        stream: Option<usize>,
    ) -> Result<()> {
        if let Some(index) = stream {
            asset.track(index)?;
        }
        let frames = wave::source_frames(asset)?;
        let total = self.frame_count();
        if at > total || total.checked_add(frames).is_none() {
            return Err(Error::new(
                "INVALID_TIMELINE",
                "插入点必须位于当前时间线内。",
            ));
        }
        let mut ids: HashSet<_> = self.clips.iter().map(|clip| clip.id.clone()).collect();
        let mut allocate = (0..).map(|index| format!("insert-{revision}-{index}"));
        let mut next_id = || allocate.by_ref().find(|id| ids.insert(id.clone())).unwrap();
        let added = Clip {
            id: next_id(),
            source_id: asset.id.clone(),
            source_start_frame: 0,
            source_end_frame: frames,
            stream,
        };

        // Source-level routing inherited by older projects applies to the
        // existing occurrences and must not silence a newly added copy.
        if !self.mutes.is_empty() && self.mute_roots.is_none() {
            self.mute_roots = Some(
                self.clips
                    .iter()
                    .map(|clip| self.root(clip).to_owned())
                    .collect(),
            );
        }
        let cut = self
            .placed()
            .enumerate()
            .find_map(|(index, (_, range))| (at < range.end).then(|| (index, at - range.start)));
        match cut {
            Some((index, 0)) => self.clips.insert(index, added),
            Some((index, offset)) => {
                let left = &mut self.clips[index];
                let mut right = left.clone();
                right.id = next_id();
                right.source_start_frame += offset;
                left.source_end_frame = right.source_start_frame;
                let origins = vec![(right.id.clone(), left.id.clone())];
                self.clips.splice(index + 1..index + 1, [added, right]);
                self.remember_origins(origins);
            }
            None => self.clips.push(added),
        }
        for trace in &mut self.edit_traces {
            if trace.frame >= at {
                trace.frame += frames;
            }
        }
        self.edit_traces.push(EditTrace {
            reason: None,
            frame: at,
            kind: "insert".into(),
            movement: None,
            deletion: None,
            text: asset
                .path
                .file_name()
                .unwrap_or(asset.path.as_os_str())
                .to_string_lossy()
                .into_owned(),
        });
        Ok(())
    }

    pub(crate) fn root<'a>(&'a self, clip: &'a Clip) -> &'a str {
        self.lineage.get(&clip.id).unwrap_or(&clip.id)
    }

    pub(crate) fn structure_key(&self, clip: &Clip, word_id: &str) -> String {
        word_occurrence_id(self.root(clip), word_id)
    }

    pub(crate) fn placed(&self) -> impl Iterator<Item = (&Clip, Range)> {
        self.clips.iter().scan(0, |start, clip| {
            let range = Range {
                start: *start,
                end: *start + clip.source().len(),
            };
            *start = range.end;
            Some((clip, range))
        })
    }

    pub(crate) fn edit(
        &mut self,
        command: EditCommand,
        revision: u64,
        mut describe: impl FnMut(&Self, Range) -> Result<TraceText>,
    ) -> Result<()> {
        match command {
            EditCommand::MoveClip { clip_id, before_id } => {
                let lookup = |id: &str| {
                    self.clips
                        .iter()
                        .position(|clip| clip.id == id)
                        .ok_or_else(|| Error::new("UNKNOWN_RANGE", "该片段在当前序列中不存在。"))
                };
                let from = lookup(&clip_id)?;
                let to = before_id
                    .as_deref()
                    .map(lookup)
                    .transpose()?
                    .unwrap_or(self.clips.len());
                let (_, moved) = self.placed().nth(from).unwrap();
                let destination = self
                    .placed()
                    .nth(to)
                    .map_or(self.frame_count(), |(_, range)| range.start);
                let movement = self.capture_move(moved.start, moved.end, revision);
                self.move_range(
                    moved.start,
                    moved.end,
                    destination,
                    revision,
                    Some(movement),
                    describe,
                )?;
            }
            EditCommand::DeleteRanges { mut ranges } => {
                let total = self.frame_count();
                if ranges.is_empty()
                    || ranges
                        .iter()
                        .any(|range| range.start >= range.end || range.end > total)
                {
                    return Err(Error::new(
                        "INVALID_TIMELINE",
                        "删除范围必须是当前序列中的非空半开帧区间。",
                    ));
                }
                ranges.sort_unstable_by_key(|range| range.start);
                let mut cuts: Vec<Range> = Vec::with_capacity(ranges.len());
                for range in ranges {
                    if let Some(prior) = cuts.last_mut().filter(|prior| range.start <= prior.end) {
                        prior.end = prior.end.max(range.end);
                    } else {
                        cuts.push(range);
                    }
                }
                let mut removed = 0;
                let mut traces = Vec::new();
                let prefix = format!("delete-{revision}-");
                let next_delete = self
                    .edit_traces
                    .iter()
                    .filter_map(|trace| {
                        trace
                            .deletion
                            .as_ref()?
                            .id
                            .strip_prefix(&prefix)?
                            .parse::<usize>()
                            .ok()
                    })
                    .max()
                    .map_or(0, |last| last + 1);
                for (index, &cut) in cuts.iter().enumerate() {
                    let frame = cut.start - removed;
                    let TraceText { text, partial } = describe(self, cut)?;
                    let deletion = self.capture_deletion(cut, revision, next_delete + index);
                    if partial || text.is_empty() {
                        traces.push(EditTrace {
                            reason: None,
                            frame,
                            kind: "delete_partial".into(),
                            movement: None,
                            deletion: Some(deletion.clone()),
                            text: if partial {
                                "剪口经过未完整对齐的字幕".into()
                            } else {
                                format!("已删除 {:.2} 秒音频", cut.len() as f64 / wave::RATE as f64)
                            },
                        });
                    }
                    if !text.is_empty() {
                        traces.push(EditTrace {
                            reason: None,
                            frame,
                            kind: "delete".into(),
                            movement: None,
                            deletion: Some(deletion),
                            text,
                        });
                    }
                    removed += cut.len();
                }
                let mut ids: HashSet<_> = self.clips.iter().map(|clip| clip.id.clone()).collect();
                let mut split_ids = (0..).map(|index| format!("split-{revision}-{index}"));
                let mut clips = Vec::with_capacity(self.clips.len());
                let mut origins = Vec::new();
                let mut cut_index = 0;
                for (clip, placed) in self.placed() {
                    let mut from = placed.start;
                    let mut first = true;
                    let mut keep = |start, end| {
                        if start >= end {
                            return;
                        }
                        let mut piece = clip.clone();
                        if !first {
                            piece.id = split_ids
                                .by_ref()
                                .find(|id| ids.insert(id.clone()))
                                .unwrap();
                            origins.push((piece.id.clone(), clip.id.clone()));
                        }
                        first = false;
                        piece.source_start_frame += start - placed.start;
                        piece.source_end_frame = clip.source_start_frame + end - placed.start;
                        clips.push(piece);
                    };
                    while cut_index < cuts.len() && cuts[cut_index].start < placed.end {
                        let cut = cuts[cut_index];
                        keep(from, cut.start.min(placed.end));
                        from = from.max(cut.end);
                        if cut.end > placed.end {
                            break;
                        }
                        cut_index += 1;
                    }
                    keep(from, placed.end);
                }
                for trace in &mut self.edit_traces {
                    trace.frame -= cuts
                        .iter()
                        .map(|cut| trace.frame.min(cut.end).saturating_sub(cut.start))
                        .sum::<u64>();
                }
                self.clips = clips;
                self.remember_origins(origins);
                self.edit_traces.extend(traces);
            }
            EditCommand::MoveRange { start, end, before } => {
                if start >= end || end > self.frame_count() || before > self.frame_count() {
                    return Err(Error::new(
                        "INVALID_TIMELINE",
                        "请选择主序列中的有效移动范围和落点。",
                    ));
                }
                let movement = self.capture_move(start, end, revision);
                self.move_range(start, end, before, revision, Some(movement), describe)?
            }
            EditCommand::RestoreMove { move_id } => self.restore_move(&move_id, revision)?,
            EditCommand::RestoreDelete {
                delete_id,
                selection: None,
            } => self.restore_delete(&delete_id, revision, None)?,
            EditCommand::RestoreDelete {
                selection: Some(_), ..
            }
            | EditCommand::InsertAsset { .. }
            | EditCommand::AddMark { .. }
            | EditCommand::SetStructure { .. }
            | EditCommand::ChangeMark { .. }
            | EditCommand::CorrectText { .. } => {
                unreachable!("metadata commands are handled by Store")
            }
        }
        Ok(())
    }

    fn remember_origins(&mut self, origins: Vec<(String, String)>) {
        for (id, parent) in origins {
            let root = self.lineage.get(&parent).cloned().unwrap_or(parent);
            self.lineage.insert(id, root);
        }
        let kept: HashSet<_> = self.clips.iter().map(|clip| clip.id.as_str()).collect();
        self.lineage.retain(|id, _| kept.contains(id.as_str()));
    }

    fn move_range(
        &mut self,
        start: u64,
        end: u64,
        before: u64,
        revision: u64,
        movement: Option<move_trace::Movement>,
        mut describe: impl FnMut(&Self, Range) -> Result<TraceText>,
    ) -> Result<()> {
        let total = self.frame_count();
        if start >= end || end > total || before > total {
            return Err(Error::new(
                "INVALID_TIMELINE",
                "请选择主序列中的有效移动范围和落点。",
            ));
        }
        if (start..=end).contains(&before) {
            return Ok(());
        }
        let TraceText { text, partial } = describe(self, Range { start, end })?;
        let bounds = if before < start {
            [(0, before), (start, end), (before, start), (end, total)]
        } else {
            [(0, start), (end, before), (start, end), (before, total)]
        };
        let mut clips: [Vec<Clip>; 4] = Default::default();
        let mut ids: HashSet<_> = self.clips.iter().map(|clip| clip.id.clone()).collect();
        let mut new_ids = (0..).map(|index| format!("split-{revision}-{index}"));
        let mut origins = Vec::new();
        for (clip, placed) in self.placed() {
            let mut parts: Vec<_> = bounds
                .iter()
                .copied()
                .enumerate()
                .filter_map(|(index, (start, end))| {
                    placed
                        .intersect(Range { start, end })
                        .map(|range| (index, range))
                })
                .collect();
            parts.sort_unstable_by_key(|(_, range)| range.start);
            for (part_index, (index, range)) in parts.into_iter().enumerate() {
                let mut piece = clip.clone();
                if part_index > 0 {
                    piece.id = new_ids.by_ref().find(|id| ids.insert(id.clone())).unwrap();
                    origins.push((piece.id.clone(), clip.id.clone()));
                }
                piece.source_start_frame = clip.source_start_frame + range.start - placed.start;
                piece.source_end_frame = clip.source_start_frame + range.end - placed.start;
                clips[index].push(piece);
            }
        }
        for trace in &mut self.edit_traces {
            let mut offset = 0;
            for (from, to) in bounds {
                if (from..to).contains(&trace.frame) {
                    trace.frame = offset + trace.frame - from;
                    break;
                }
                offset += to - from;
            }
        }
        self.clips = clips.into_iter().flatten().collect();
        self.remember_origins(origins);
        if let Some(movement) = movement {
            self.edit_traces.push(EditTrace {
                reason: None,
                movement: Some(movement),
                deletion: None,
                frame: if before > end {
                    before - (end - start)
                } else {
                    before
                },
                kind: "move".into(),
                text: if text.is_empty() {
                    if partial {
                        "片段含未完整对齐的字幕".into()
                    } else {
                        "音频片段".into()
                    }
                } else if partial {
                    format!("{text}（另含未完整对齐的字幕）")
                } else {
                    text
                },
            });
        }
        Ok(())
    }

    pub(crate) fn trace_count(&self) -> usize {
        self.edit_traces.len()
    }

    pub(crate) fn explain_traces(&mut self, from: usize, reason: &str) {
        for trace in &mut self.edit_traces[from..] {
            trace.reason = Some(reason.to_owned());
        }
    }

    pub(crate) fn frame_count(&self) -> u64 {
        self.clips.iter().map(|clip| clip.source().len()).sum()
    }

    pub(crate) fn plan(
        &self,
        cache_root: PathBuf,
        snapshot: &Snapshot,
        request: &crate::playback::PlayRequest,
    ) -> Result<PlaybackPlan> {
        let total = self.frame_count();
        if total == 0 {
            return Err(Error::new("EMPTY_EDIT", "序列中没有剩余音频。"));
        }
        let range = Range {
            start: wave::to_frame(request.start_us),
            end: request.end_us.map(wave::to_frame).unwrap_or(total),
        };
        if range.start >= range.end || range.end > total {
            return Err(Error::new(
                "INVALID_WAVE_RANGE",
                "请选择当前音频内的有效区间。",
            ));
        }
        let mut parts = Vec::new();
        for (clip, placed) in self.placed() {
            let Some(hit) = placed.intersect(range) else {
                continue;
            };
            let number = snapshot
                .assets
                .iter()
                .position(|asset| asset.id == clip.source_id)
                .ok_or_else(unknown_asset)?;
            let source = Range {
                start: clip.source_start_frame + hit.start - placed.start,
                end: clip.source_start_frame + hit.end - placed.start,
            };
            parts.extend(wave::route_parts(
                number,
                &snapshot.assets[number],
                request.stream.or(clip.stream),
                source,
                if self
                    .mute_roots
                    .as_ref()
                    .is_none_or(|roots| roots.contains(self.root(clip)))
                {
                    &self.mutes
                } else {
                    &[]
                },
            ));
        }
        Ok(PlaybackPlan {
            cache_root,
            assets: snapshot.assets.clone(),
            revision: snapshot.revision,
            range,
            parts,
        })
    }

    pub(crate) fn project_word(
        &self,
        asset: &Asset,
        stream: usize,
        word: &Word,
    ) -> Vec<WordPosition> {
        let origin = asset.media.start_us.unwrap_or(0);
        let relative = |time: i64| wave::to_frame(time.saturating_sub(origin).max(0) as u64);
        let source = Range {
            start: relative(word.start_us),
            end: relative(word.end_us),
        };
        self.placed()
            .filter(|(clip, _)| {
                clip.source_id == asset.id && clip.stream.is_none_or(|index| index == stream)
            })
            .filter_map(|(clip, placed)| {
                let hit = clip.source().intersect(source)?;
                Some(WordPosition {
                    clip_id: clip.id.clone(),
                    start_frame: placed.start + hit.start - clip.source_start_frame,
                    end_frame: placed.start + hit.end - clip.source_start_frame,
                })
            })
            .collect()
    }
}

pub(crate) fn unknown_asset() -> Error {
    Error::new("ASSET_NOT_FOUND", "找不到指定素材。")
}

pub(crate) fn find_asset<'a>(assets: &'a [Asset], id: &str) -> Result<&'a Asset> {
    assets
        .iter()
        .find(|asset| asset.id == id)
        .ok_or_else(unknown_asset)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WordPosition {
    clip_id: String,
    pub(crate) start_frame: u64,
    end_frame: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocateView {
    pub revision: u64,
    pub positions: Vec<WordPosition>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineView {
    sequence_id: String,
    revision: u64,
    sample_rate: u64,
    sample_count: u64,
    clips: Vec<PlacedClip>,
    sync_groups: Vec<SyncGroup>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlacedClip {
    #[serde(flatten)]
    clip: Clip,
    sync_group_id: String,
    occurrence: String,
    timeline_start_frame: u64,
    timeline_end_frame: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SyncGroup {
    id: String,
    source_id: String,
    primary_stream: usize,
    tracks: Vec<SyncedTrack>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SyncedTrack {
    stream: usize,
    offset_frames: Option<i64>,
    role: TrackRole,
}

impl TimelineView {
    pub(crate) fn new(snapshot: &Snapshot, sequence: &Sequence, asset_id: Option<&str>) -> Self {
        let clips = sequence
            .placed()
            .map(|(clip, range)| PlacedClip {
                sync_group_id: clip.source_id.clone(),
                occurrence: sequence.root(clip).to_owned(),
                clip: clip.clone(),
                timeline_start_frame: range.start,
                timeline_end_frame: range.end,
            })
            .collect();
        let sync_groups = snapshot
            .assets
            .iter()
            .map(|asset| SyncGroup {
                id: asset.id.clone(),
                source_id: asset.id.clone(),
                primary_stream: asset.media.primary_stream_index,
                tracks: asset
                    .media
                    .tracks
                    .iter()
                    .map(|track| SyncedTrack {
                        stream: track.stream_index,
                        offset_frames: track.start_us.map(|start| {
                            let offset = start.saturating_sub(asset.media.start_us.unwrap_or(0));
                            let frames = wave::to_frame(offset.unsigned_abs()) as i64;
                            if offset.is_negative() {
                                -frames
                            } else {
                                frames
                            }
                        }),
                        role: track.role,
                    })
                    .collect(),
            })
            .collect();
        Self {
            sequence_id: asset_id
                .map_or_else(|| MAIN_SEQUENCE_ID.to_owned(), |id| format!("source:{id}")),
            revision: snapshot.revision,
            sample_rate: wave::RATE,
            sample_count: sequence.frame_count(),
            clips,
            sync_groups,
        }
    }
}
