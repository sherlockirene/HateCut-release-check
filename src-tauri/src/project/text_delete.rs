use super::{
    error::{Error, Result},
    speech_jobs::{AlignmentRequest, source_key},
    store::Store,
};
use crate::{
    manuscript::Quote,
    media::{TrackDocument, Word},
    timeline::{self, EditCommand, TimelineView},
    wave,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDeleteSlice {
    pub id: String,
    pub text: String,
    pub from: usize,
    pub to: usize,
    #[serde(default)]
    pub clip_id: Option<String>,
    #[serde(default)]
    pub word_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum QuotedDeletion {
    Single(Quote),
    Batch { deletions: Vec<Quote> },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDeletePlan {
    project: PathBuf,
    targets: Vec<Target>,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    occurrence: String,
    asset_id: String,
    stream: usize,
    source: String,
    cue: Word,
    from: usize,
    to: usize,
}

fn stale() -> Error {
    Error::new("STALE_TEXT_RANGE", "选中的文字或音频已改变，原音已保留。")
}

fn unresolved() -> Error {
    Error::new("ALIGNMENT_REQUIRED", "选区的剪口无法可靠定位，原音已保留。")
}

fn text_slice(text: &str, from: usize, to: usize) -> Result<&str> {
    let mut offset = 0;
    let mut start = None;
    for (byte, char) in text
        .char_indices()
        .chain(std::iter::once((text.len(), '\0')))
    {
        if offset == from {
            start = Some(byte);
        }
        if offset == to {
            return start
                .and_then(|start| text.get(start..byte))
                .filter(|s| !s.is_empty())
                .ok_or_else(unresolved);
        }
        offset += char.len_utf16();
    }
    Err(unresolved())
}

fn matching_units(words: &[Word], target: &Target) -> Result<(i64, i64)> {
    if target.from == 0 && target.to == target.cue.text.encode_utf16().count() {
        return Ok((target.cue.start_us, target.cue.end_us));
    }
    let mut offset = 0;
    let mut selected = Vec::new();
    for word in words {
        let start = offset;
        offset += word.text.encode_utf16().count();
        if offset <= target.from || start >= target.to {
            continue;
        }
        let from = target.from.saturating_sub(start);
        let to = target.to.min(offset) - start;
        let text = text_slice(&word.text, from, to)?;
        let all_spoken = word
            .text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>();
        let selected_spoken = text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>();
        if !word.character_timed || all_spoken.is_empty() || selected_spoken != all_spoken {
            return Err(unresolved());
        }
        selected.push(word);
    }
    let (Some(first), Some(last)) = (selected.first(), selected.last()) else {
        return Err(unresolved());
    };
    Ok((first.start_us, last.end_us))
}

fn refined_family<'a>(words: &'a [Word], expected_text: &str) -> Result<&'a [Word]> {
    let root = &words.first().ok_or_else(stale)?.id;
    let mut remaining = expected_text;
    for (ordinal, word) in words.iter().enumerate() {
        let expected_id = if ordinal == 0 {
            root.clone()
        } else {
            format!("{root}:speech:{ordinal}")
        };
        if word.id != expected_id || !word.character_timed {
            return Err(stale());
        }
        remaining = remaining.strip_prefix(&word.text).ok_or_else(stale)?;
        if remaining.is_empty() {
            return Ok(&words[..=ordinal]);
        }
    }
    Err(stale())
}

fn current_units<'a>(doc: &'a TrackDocument, cue: &Word) -> Result<&'a [Word]> {
    let index = doc
        .words
        .iter()
        .position(|word| word.id == cue.id)
        .ok_or_else(stale)?;
    if doc.words[index] == *cue {
        return Ok(&doc.words[index..=index]);
    }
    let family = refined_family(&doc.words[index..], &cue.text)?;
    if family
        .iter()
        .any(|word| word.start_us < cue.start_us || word.end_us > cue.end_us)
    {
        return Err(stale());
    }
    Ok(family)
}

impl Store {
    pub fn align_selection(&self, quote: &Quote) -> Result<()> {
        let slices = self.manuscript()?.deletion_selection(quote)?;
        self.prepare_text_delete_with_priority(slices, false, true)?;
        Ok(())
    }

    pub fn prepare_quoted_delete(&self, quote: &Quote) -> Result<TextDeletePlan> {
        self.prepare_text_delete_with_priority(
            self.manuscript()?.deletion_selection(quote)?,
            false,
            false,
        )
    }

    pub fn prepare_quoted_deletions(&self, request: QuotedDeletion) -> Result<TextDeletePlan> {
        match request {
            QuotedDeletion::Single(quote) => self.prepare_quoted_delete(&quote),
            QuotedDeletion::Batch { deletions } => {
                let manuscript = self.manuscript()?;
                let selections = manuscript.deletion_selections(&deletions)?;
                self.prepare_text_delete_with_priority(selections, false, false)
            }
        }
    }

    pub fn prepare_text_delete(&self, selection: Vec<TextDeleteSlice>) -> Result<TextDeletePlan> {
        self.prepare_text_delete_with_priority(selection, true, false)
    }

    fn prepare_text_delete_with_priority(
        &self,
        selection: Vec<TextDeleteSlice>,
        interactive: bool,
        refine_full: bool,
    ) -> Result<TextDeletePlan> {
        if selection.is_empty() {
            return Err(unresolved());
        }
        let project = self
            .0
            .canonicalize()
            .map_err(|error| Error::new("PROJECT_IO", error.to_string()))?;
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let snapshot = Self::read(&transaction)?.current.with_routes();
        let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
        let clips: BTreeMap<_, _> = sequence
            .clips
            .iter()
            .map(|clip| (clip.id.as_str(), clip))
            .collect();
        let needs_projection = selection.iter().any(|selected| {
            selected.word_id.is_none()
                || selected
                    .clip_id
                    .as_deref()
                    .is_none_or(|id| !clips.contains_key(id))
        });
        let projected = needs_projection
            .then(|| Self::project_document(&transaction, &snapshot, &sequence))
            .transpose()?;
        let words: BTreeMap<_, _> = projected
            .as_ref()
            .into_iter()
            .flat_map(|projection| &projection.words)
            .map(|word| (word.id.as_str(), word))
            .collect();
        let mut documents = BTreeMap::new();
        let mut targets = Vec::new();
        let mut missing = Vec::new();
        let mut text = String::new();
        for selected in selection {
            let (clip, word_id) = match (
                selected.clip_id.as_deref().and_then(|id| clips.get(id)),
                selected.word_id.as_deref(),
            ) {
                (Some(clip), Some(word)) => (*clip, word),
                _ => {
                    let word = words.get(selected.id.as_str()).ok_or_else(stale)?;
                    if word.partial {
                        return Err(stale());
                    }
                    (
                        *clips.get(word.clip_id.as_str()).ok_or_else(stale)?,
                        word.word_id.as_str(),
                    )
                }
            };
            let occurrence = sequence.root(clip);
            if timeline::word_occurrence_id(occurrence, word_id) != selected.id {
                return Err(stale());
            }
            text.push_str(text_slice(&selected.text, selected.from, selected.to)?);
            let asset = timeline::find_asset(&snapshot.assets, &clip.source_id)?;
            let stream = clip.stream.unwrap_or(asset.media.primary_stream_index);
            let key = (asset.id.as_str(), stream);
            let doc = match documents.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Self::read_track_document(&transaction, &asset.id, stream)?)
                }
            };
            let index = doc
                .words
                .iter()
                .position(|cue| cue.id == word_id)
                .ok_or_else(stale)?;
            let mut cue = doc.words[index].clone();
            let ready = if cue.text == selected.text {
                None
            } else {
                let family = refined_family(&doc.words[index..], &selected.text)?;
                cue.text = selected.text;
                cue.end_us = family.last().unwrap().end_us;
                cue.character_timed = false;
                Some(family)
            };
            let origin = asset.media.start_us.unwrap_or(0);
            let frame = |time: i64| wave::to_frame(time.saturating_sub(origin).max(0) as u64);
            if frame(cue.start_us) < clip.source_start_frame
                || frame(cue.end_us) > clip.source_end_frame
            {
                return Err(stale());
            }
            let target = Target {
                occurrence: occurrence.to_owned(),
                asset_id: asset.id.clone(),
                stream,
                source: source_key(asset)?,
                cue,
                from: selected.from,
                to: selected.to,
            };
            let units = ready.unwrap_or_else(|| std::slice::from_ref(&target.cue));
            if (refine_full && ready.is_none() && !target.cue.character_timed)
                || matching_units(units, &target).is_err()
            {
                if ready.is_some() || target.cue.character_timed {
                    return Err(unresolved());
                }
                missing.push(targets.len());
            }
            targets.push(target);
        }
        transaction.commit()?;
        let requests = missing
            .iter()
            .map(|&index| {
                let target = &targets[index];
                Ok(AlignmentRequest {
                    asset: timeline::find_asset(&snapshot.assets, &target.asset_id)?,
                    stream: target.stream,
                    source: &target.source,
                    cue: &target.cue,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        self.await_alignment(&requests, interactive)?;
        if !missing.is_empty() {
            let transaction = connection.transaction()?;
            let mut documents = BTreeMap::new();
            for &index in &missing {
                let target = &targets[index];
                let key = (target.asset_id.as_str(), target.stream);
                let document = match documents.entry(key) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(Self::read_track_document(&transaction, key.0, key.1)?)
                    }
                };
                let units = current_units(document, &target.cue)?;
                if refine_full && units.iter().any(|w| !w.character_timed) {
                    return Err(unresolved());
                }
                matching_units(units, target)?;
            }
        }
        Ok(TextDeletePlan {
            project,
            targets,
            text,
        })
    }

    pub fn apply_text_delete(&self, plan: TextDeletePlan, desktop: bool) -> Result<TimelineView> {
        self.apply_text_delete_edit(plan, desktop, None)
    }

    pub fn apply_text_delete_once(
        &self,
        plan: TextDeletePlan,
        desktop: bool,
        id: &str,
        identity: &str,
    ) -> Result<serde_json::Value> {
        self.apply_text_delete_edit(plan, desktop, Some((id, identity)))?;
        self.manuscript_operation(id, Some(identity))?
            .ok_or_else(|| Error::new("PROJECT_IO", "找不到这次删除的提交记录。"))
    }

    fn apply_text_delete_edit(
        &self,
        plan: TextDeletePlan,
        desktop: bool,
        operation: Option<(&str, &str)>,
    ) -> Result<TimelineView> {
        if self.0.canonicalize().ok().as_ref() != Some(&plan.project) {
            return Err(stale());
        }
        let actor = if desktop { "desktop" } else { "cli" };
        let snapshot = self.write_main_edit(actor, operation, |state, tx| {
            let mut ranges = Vec::new();
            let mut documents = BTreeMap::new();
            let mut sources = BTreeMap::new();
            let sequence = state
                .current
                .draft
                .project_sequence(&state.current.assets)?;
            let mut placed = BTreeMap::<&str, Vec<_>>::new();
            for (clip, range) in sequence.placed() {
                placed
                    .entry(sequence.root(clip))
                    .or_default()
                    .push((clip, range));
            }
            for target in &plan.targets {
                let asset = timeline::find_asset(&state.current.assets, &target.asset_id)?;
                let origin = asset.media.start_us.unwrap_or(0);
                let primary = state
                    .current
                    .draft
                    .primary_streams
                    .get(&asset.id)
                    .copied()
                    .unwrap_or(asset.media.primary_stream_index);
                let source = match sources.entry(asset.id.as_str()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(source_key(asset)?)
                    }
                };
                if *source != target.source {
                    return Err(stale());
                }
                let key = (target.asset_id.clone(), target.stream);
                let doc = match documents.entry(key.clone()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(Self::read_track_document(tx, &key.0, key.1)?)
                    }
                };
                let (start, end) = matching_units(current_units(doc, &target.cue)?, target)?;
                let frame = |time: i64| wave::to_frame(time.saturating_sub(origin).max(0) as u64);
                let (start, end) = (frame(start), frame(end));
                let mut matches = placed
                    .get(target.occurrence.as_str())
                    .ok_or_else(stale)?
                    .iter()
                    .filter(|(clip, _)| {
                        clip.source_id == target.asset_id
                            && clip.stream.unwrap_or(primary) == target.stream
                            && start >= clip.source_start_frame
                            && end <= clip.source_end_frame
                            && start < end
                    });
                let (clip, placed) = matches.next().ok_or_else(stale)?;
                if matches.next().is_some() {
                    return Err(stale());
                }
                ranges.push(wave::Range {
                    start: placed.start + start - clip.source_start_frame,
                    end: placed.start + end - clip.source_start_frame,
                });
            }
            let revision = state.current.revision;
            let mut sequence = sequence.into_owned();
            sequence.edit(
                EditCommand::DeleteRanges { ranges },
                revision,
                |sequence, range| {
                    Self::describe_timeline_range(
                        tx,
                        &state.current,
                        &mut documents,
                        sequence,
                        range,
                    )
                },
            )?;
            let mut draft = state.current.draft.clone();
            draft.main_sequence = Some(sequence);
            state.apply(draft);
            Ok(true)
        })?;
        let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
        Ok(TimelineView::new(&snapshot, &sequence, None))
    }
}
