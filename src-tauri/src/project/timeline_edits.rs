use super::{
    error::{Error, Result},
    history::HistoryMark,
    model::{Mark, MarkAnchor, Snapshot, validate_content_mark},
    store::{State, Store, check_revision},
};
use crate::{
    media::{self, StructureKind, TrackDocument},
    timeline, wave,
};
use rusqlite::{Connection, Transaction, params};
use std::collections::BTreeMap;

impl Store {
    pub fn timeline_read(&self, asset: Option<&str>) -> Result<timeline::TimelineView> {
        let snapshot = self.snapshot()?;
        let sequence = match asset {
            Some(id) => snapshot
                .draft
                .asset_sequence(timeline::find_asset(&snapshot.assets, id)?, false)?,
            None => snapshot.draft.project_sequence(&snapshot.assets)?,
        };
        Ok(timeline::TimelineView::new(&snapshot, &sequence, asset))
    }

    pub fn timeline_compose(
        &self,
        revision: u64,
        clips: Vec<timeline::Clip>,
    ) -> Result<timeline::TimelineView> {
        let snapshot = self.write(|state| {
            check_revision(&state.current, revision)?;
            let sequence = timeline::Sequence::compose(clips, &state.current.assets)?;
            if state.current.draft.main_sequence.as_ref() == Some(&sequence) {
                return Ok(false);
            }
            let mut next = state.current.draft.clone();
            next.main_sequence = Some(sequence);
            state.apply(next);
            Ok(true)
        })?;
        Ok(timeline::TimelineView::new(
            &snapshot,
            snapshot.draft.main_sequence.as_ref().unwrap(),
            None,
        ))
    }

    pub fn timeline_edit(
        &self,
        revision: u64,
        command: timeline::EditCommand,
    ) -> Result<timeline::TimelineView> {
        self.timeline_edit_as(revision, command, "cli")
    }

    pub(crate) fn timeline_desktop_edit(
        &self,
        revision: u64,
        command: timeline::EditCommand,
    ) -> Result<timeline::TimelineView> {
        self.timeline_edit_as(revision, command, "desktop")
    }

    fn timeline_edit_as(
        &self,
        revision: u64,
        command: timeline::EditCommand,
        actor: &str,
    ) -> Result<timeline::TimelineView> {
        let snapshot = self.write_as(actor, |state, transaction| {
            let can_rebase = matches!(
                &command,
                timeline::EditCommand::AddMark { .. }
                    | timeline::EditCommand::SetStructure {
                        structure: StructureKind::Paragraph,
                        ..
                    }
            );
            if !can_rebase || revision > state.current.revision {
                check_revision(&state.current, revision)?;
            }
            let stale = revision < state.current.revision;
            let current = state
                .current
                .draft
                .project_sequence(&state.current.assets)?
                .into_owned();
            let mut sequence = current.clone();
            let marked = Self::apply_timeline_command(
                state,
                transaction,
                &mut sequence,
                command,
                revision,
                actor,
                stale,
            )?;
            if current == sequence {
                return Ok(marked);
            }
            let mut next = state.current.draft.clone();
            next.main_sequence = Some(sequence);
            state.apply(next);
            Ok(true)
        })?;
        let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
        Ok(timeline::TimelineView::new(&snapshot, &sequence, None))
    }

    pub(super) fn apply_timeline_command(
        state: &mut State,
        transaction: &Transaction<'_>,
        sequence: &mut timeline::Sequence,
        command: timeline::EditCommand,
        revision: u64,
        actor: &str,
        stale: bool,
    ) -> Result<bool> {
        match command {
            timeline::EditCommand::AddMark {
                targets,
                kind,
                origin,
                note,
            } => {
                let mut groups = BTreeMap::<_, Vec<_>>::new();
                for target in targets {
                    let (clip, stream) =
                        Self::timeline_text_target(&state.current, sequence, &target)?;
                    groups
                        .entry((clip.source_id.clone(), stream))
                        .or_default()
                        .push((target, clip));
                }
                if groups.is_empty() {
                    return Err(Error::new("INVALID_MARK", "请选择要标记的文字。"));
                }
                for ((asset_id, stream), selected) in groups {
                    let document = Self::read_track_document(transaction, &asset_id, stream)?;
                    let words: BTreeMap<_, _> = document
                        .words
                        .iter()
                        .map(|word| (word.id.as_str(), word))
                        .collect();
                    let asset = timeline::find_asset(&state.current.assets, &asset_id)?;
                    let time_origin = asset.media.start_us.unwrap_or(0);
                    let mut ids = Vec::with_capacity(selected.len());
                    for (target, clip) in selected {
                        let word = words.get(target.word_id.as_str()).ok_or_else(|| {
                            Error::new("UNKNOWN_RANGE", "文字已从当前源轨文稿移除。")
                        })?;
                        Self::timeline_word_start(clip, word, time_origin, &target)?;
                        ids.push(target.word_id);
                    }
                    ids.sort_unstable();
                    ids.dedup();
                    let mut document = document;
                    let mut mark = Mark {
                        id: String::new(),
                        kind: kind.clone(),
                        origin: origin.clone(),
                        note: note.clone(),
                        anchor: MarkAnchor {
                            scope: "source".to_owned(),
                            ids,
                        },
                    };
                    validate_content_mark(&mark)?;
                    mark.id = ((state.current.change + 1)..)
                        .map(|number| format!("track-mark-{number}"))
                        .find(|id| document.marks.iter().all(|existing| existing.id != *id))
                        .unwrap();
                    if actor == "desktop" {
                        state.added_marks.push(HistoryMark {
                            asset_id: asset_id.clone(),
                            stream,
                            mark: mark.clone(),
                        });
                    }
                    document.marks.push(mark);
                    transaction.execute(
                        "UPDATE track_documents SET data = ?1 WHERE asset_id = ?2 AND stream = ?3",
                        params![serde_json::to_string(&document)?, asset_id, stream as i64],
                    )?;
                }
                return Ok(true);
            }
            timeline::EditCommand::SetStructure {
                target,
                structure,
                summary,
            } => {
                let (clip, stream) = Self::timeline_text_target(&state.current, sequence, &target)?;
                if matches!(&structure, StructureKind::Heading { level, title } if !(1..=3).contains(level) || title.trim().is_empty())
                {
                    return Err(Error::new(
                        "INVALID_STRUCTURE",
                        "请输入标题，并选择 1 至 3 级。",
                    ));
                }
                let asset = timeline::find_asset(&state.current.assets, &clip.source_id)?;
                let document = Self::read_track_document(transaction, &clip.source_id, stream)?;
                let word = document
                    .words
                    .iter()
                    .find(|word| word.id == target.word_id)
                    .ok_or_else(|| Error::new("UNKNOWN_RANGE", "文字已从当前源轨文稿移除。"))?;
                let origin = asset.media.start_us.unwrap_or(0);
                let start = Self::timeline_word_start(clip, word, origin, &target)?;
                let key = sequence.structure_key(clip, &target.word_id);
                if stale
                    && sequence
                        .structure
                        .get(&key)
                        .is_some_and(|entry| entry.kind != structure)
                {
                    return Err(Error::new(
                        "STRUCTURE_CONFLICT",
                        "这条文字的结构刚被改过。请查看最新标题或段落后再保存。",
                    ));
                }
                sequence.structure.insert(
                    key.clone(),
                    timeline::StructureAnchor {
                        source_frame: start,
                        summary: if matches!(structure, StructureKind::Heading { .. }) {
                            summary.or_else(|| {
                                sequence
                                    .structure
                                    .get(&key)
                                    .and_then(|entry| entry.summary.clone())
                            })
                        } else {
                            None
                        },
                        kind: structure,
                    },
                );
            }
            timeline::EditCommand::ChangeMark {
                key,
                kind,
                note,
                remove,
            } => {
                let mut parts = key.splitn(3, ':');
                let id = parts.next().unwrap_or_default();
                let stream = parts.next().and_then(|value| value.parse::<usize>().ok());
                let mark_id = parts.next();
                let (Some(stream), Some(mark_id)) = (stream, mark_id) else {
                    return Err(Error::new("UNKNOWN_REFERENCE", "找不到指定标记。"));
                };
                let mut doc = Self::read_track_document(transaction, id, stream)?;
                let index = doc
                    .marks
                    .iter()
                    .position(|mark| mark.id == mark_id)
                    .ok_or_else(|| Error::new("UNKNOWN_REFERENCE", "找不到指定标记。"))?;
                if remove {
                    doc.marks.remove(index);
                } else {
                    let mark = &mut doc.marks[index];
                    if let Some(kind) = kind {
                        mark.kind = kind;
                    }
                    if let Some(note) = note {
                        mark.note = note;
                    }
                    validate_content_mark(mark)?;
                }
                transaction.execute(
                    "UPDATE track_documents SET data=?1 WHERE asset_id=?2 AND stream=?3",
                    params![serde_json::to_string(&doc)?, id, stream as i64],
                )?;
                return Ok(true);
            }
            timeline::EditCommand::CorrectText {
                target,
                through,
                expected,
                text,
            } => {
                let (clip, stream) = Self::timeline_text_target(&state.current, sequence, &target)?;
                let asset = timeline::find_asset(&state.current.assets, &clip.source_id)?;
                let mut doc = Self::read_track_document(transaction, &clip.source_id, stream)?;
                let origin = asset.media.start_us.unwrap_or(0);
                let invalid = || {
                    Error::new(
                        "INVALID_CORRECTION",
                        "请在同一音频片段内选择完整文字，再输入校正后的正文。",
                    )
                };
                let index = |point: &timeline::TextTarget| -> Result<usize> {
                    if point.clip_id != clip.id {
                        return Err(invalid());
                    }
                    let index = doc
                        .words
                        .iter()
                        .position(|word| word.id == point.word_id)
                        .ok_or_else(invalid)?;
                    let word = &doc.words[index];
                    Self::timeline_word_start(clip, word, origin, point)?;
                    let source_frame =
                        |us: i64| wave::to_frame(us.saturating_sub(origin).max(0) as u64);
                    if source_frame(word.start_us) < clip.source_start_frame
                        || source_frame(word.end_us) > clip.source_end_frame
                    {
                        return Err(invalid());
                    }
                    Ok(index)
                };
                let first = index(&target)?;
                let last = through.as_ref().map(index).transpose()?.unwrap_or(first);
                let words = doc.words.get(first..=last).ok_or_else(invalid)?;
                if words
                    .iter()
                    .map(|word| word.text.as_str())
                    .collect::<String>()
                    != expected
                    || text.trim().is_empty()
                {
                    return Err(invalid());
                }
                if expected == text {
                    return Ok(false);
                }
                let spoken =
                    |ch: char| !crate::speech::punctuation::is_mark(ch) && !ch.is_whitespace();
                let words_changed = !expected
                    .chars()
                    .filter(|&ch| spoken(ch))
                    .eq(text.chars().filter(|&ch| spoken(ch)));
                let pieces = words
                    .iter()
                    .map(|word| word.text.as_str())
                    .collect::<Vec<_>>();
                let punctuation = (!words_changed)
                    .then(|| crate::speech::punctuation::insertions(&pieces, &text))
                    .flatten()
                    .filter(|pieces| pieces.concat() == text);
                if let Some(pieces) = punctuation {
                    for (word, piece) in doc.words[first..=last].iter_mut().zip(pieces) {
                        word.text = piece;
                    }
                } else {
                    let retired = &words[1..];
                    let retired_id = |id: &str| retired.iter().any(|word| word.id == id);
                    let anchored = doc
                        .marks
                        .iter()
                        .any(|mark| mark.anchor.ids.iter().any(|id| retired_id(id)))
                        || doc.outline.iter().any(|outline| {
                            retired_id(&outline.first_word_id) || retired_id(&outline.last_word_id)
                        })
                        || state
                            .current
                            .draft
                            .source_sequences
                            .get(&asset.id)
                            .into_iter()
                            .chain(state.current.draft.main_sequence.iter())
                            .any(|sequence| {
                                sequence
                                    .clips
                                    .iter()
                                    .filter(|clip| clip.source_id == asset.id)
                                    .any(|clip| {
                                        retired.iter().any(|word| {
                                            sequence.structure.contains_key(
                                                &sequence.structure_key(clip, &word.id),
                                            )
                                        })
                                    })
                            });
                    if anchored {
                        return Err(Error::new(
                            "CORRECTION_ANCHOR",
                            "选区中间有标记或大纲锚点，请在锚点处分开校正。",
                        ));
                    }
                    let mut corrected = words[0].clone();
                    corrected.text = text;
                    corrected.end_us = words.last().unwrap().end_us;
                    if words_changed || !retired.is_empty() {
                        corrected.character_timed = false;
                        super::speech_jobs::enqueue_corrected_cue(
                            transaction,
                            asset,
                            stream,
                            &corrected,
                        )?;
                    }
                    doc.words.splice(first..=last, [corrected]);
                }
                asset.validate_document(stream, &doc)?;
                transaction.execute(
                    "UPDATE track_documents SET data=?1 WHERE asset_id=?2 AND stream=?3",
                    params![serde_json::to_string(&doc)?, clip.source_id, stream as i64],
                )?;
                return Ok(true);
            }
            timeline::EditCommand::InsertAsset {
                asset_id,
                at_frame,
                stream,
            } => {
                let asset = timeline::find_asset(&state.current.assets, &asset_id)?;
                sequence.insert_asset(asset, at_frame, revision, stream)?;
            }
            timeline::EditCommand::RestoreDelete {
                delete_id,
                selection,
            } => {
                if delete_id.starts_with("legacy-delete-") {
                    let mut prior = transaction.prepare(
                        "SELECT draft,result FROM edit_history WHERE stack=0 AND draft!='' ORDER BY id DESC",
                    )?;
                    let mut rows = prior.query([])?;
                    let mut documents = BTreeMap::new();
                    let mut recovered = false;
                    let mut following = sequence.clone();
                    while let Some(row) = rows.next()? {
                        let prior: crate::live::Draft =
                            serde_json::from_str(&row.get::<_, String>(0)?)?;
                        let Ok(previous) = prior.project_sequence(&state.current.assets) else {
                            continue;
                        };
                        let saved_result = row
                            .get::<_, Option<String>>(1)?
                            .map(|value| serde_json::from_str::<crate::live::Draft>(&value))
                            .transpose()?;
                        let applied = saved_result
                            .as_ref()
                            .and_then(|draft| draft.project_sequence(&state.current.assets).ok());
                        recovered = sequence.recover_legacy_delete(
                            &delete_id,
                            &previous,
                            applied.as_deref().unwrap_or(&following),
                            |range, text| {
                                let trace = Self::describe_timeline_range(
                                    transaction,
                                    &state.current,
                                    &mut documents,
                                    &previous,
                                    range,
                                )?;
                                Ok(trace.text == text && !trace.partial)
                            },
                        )?;
                        if recovered {
                            break;
                        }
                        following = previous.into_owned();
                    }
                    if !recovered {
                        return Err(Error::new(
                            "DELETE_RESTORE_CONFLICT",
                            "旧记录中找不到能确认这段原音的剪辑历史。",
                        ));
                    }
                }
                let portion = selection
                    .map(|range| {
                        Self::resolve_restore_portion(
                            transaction,
                            &state.current,
                            sequence,
                            &delete_id,
                            range,
                        )
                    })
                    .transpose()?;
                sequence.restore_delete(&delete_id, revision, portion)?;
            }
            other => {
                let mut documents = BTreeMap::new();
                sequence.edit(other, revision, |sequence, range| {
                    Self::describe_timeline_range(
                        transaction,
                        &state.current,
                        &mut documents,
                        sequence,
                        range,
                    )
                })?;
            }
        }
        Ok(false)
    }

    fn resolve_restore_portion(
        db: &Connection,
        snapshot: &Snapshot,
        sequence: &timeline::Sequence,
        id: &str,
        selection: wave::Range,
    ) -> Result<timeline::RestorePortion> {
        let conflict = || {
            Error::new(
                "DELETE_RESTORE_ALIGNMENT_REQUIRED",
                "请选择这条删除痕迹中具有完整字级边界的文字，或恢复整处。",
            )
        };
        let (clip, text) = sequence.deletion_text_source(id).ok_or_else(conflict)?;
        if selection.start >= selection.end || selection.end > text.chars().count() as u64 {
            return Err(conflict());
        }
        let asset = timeline::find_asset(&snapshot.assets, &clip.source_id)?;
        let stream = clip.stream.unwrap_or_else(|| {
            snapshot
                .draft
                .primary_streams
                .get(&asset.id)
                .copied()
                .unwrap_or(asset.media.primary_stream_index)
        });
        let document = Self::read_track_document(db, &asset.id, stream)?;
        let origin = asset.media.start_us.unwrap_or(0);
        let frame = |us: i64| wave::to_frame(us.saturating_sub(origin).max(0) as u64);
        let first = document
            .words
            .partition_point(|word| frame(word.end_us) <= clip.source_start_frame);
        let mut offset = 0;
        let mut joined = String::new();
        let mut start = None;
        let mut end = None;
        for word in &document.words[first..] {
            let from = frame(word.start_us);
            let to = frame(word.end_us);
            if from >= clip.source_end_frame {
                break;
            }
            if from < clip.source_start_frame || to > clip.source_end_frame {
                return Err(conflict());
            }
            let next = offset + word.text.chars().count() as u64;
            if offset < selection.end && next > selection.start && !word.character_timed {
                return Err(conflict());
            }
            if offset == selection.start {
                start = Some(if offset == 0 {
                    clip.source_start_frame
                } else {
                    from
                });
            }
            if next == selection.end {
                end = Some(if next == text.chars().count() as u64 {
                    clip.source_end_frame
                } else {
                    to
                });
            }
            offset = next;
            joined.push_str(&word.text);
        }
        let (Some(start), Some(end)) = (start, end) else {
            return Err(conflict());
        };
        if joined != text || start >= end {
            return Err(conflict());
        }
        Ok(timeline::RestorePortion {
            source: wave::Range { start, end },
            left: text.chars().take(selection.start as usize).collect(),
            right: text.chars().skip(selection.end as usize).collect(),
        })
    }

    pub(super) fn describe_timeline_range(
        connection: &Connection,
        snapshot: &Snapshot,
        documents: &mut BTreeMap<(String, usize), TrackDocument>,
        sequence: &timeline::Sequence,
        range: wave::Range,
    ) -> Result<timeline::TraceText> {
        let mut trace = timeline::TraceText::default();
        for (clip, placed) in sequence.placed() {
            if placed.start >= range.end {
                break;
            }
            let Some(overlap) = placed.intersect(range) else {
                continue;
            };
            let asset = timeline::find_asset(&snapshot.assets, &clip.source_id)?;
            let stream = clip.stream.unwrap_or_else(|| {
                snapshot
                    .draft
                    .primary_streams
                    .get(&asset.id)
                    .copied()
                    .unwrap_or(asset.media.primary_stream_index)
            });
            if !asset.aligned_streams.contains(&stream) {
                continue;
            }
            let document = match documents.entry((asset.id.clone(), stream)) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Self::read_track_document(connection, &asset.id, stream)?)
                }
            };
            let start = clip.source_start_frame + overlap.start - placed.start;
            let end = clip.source_start_frame + overlap.end - placed.start;
            let origin = asset.media.start_us.unwrap_or(0);
            let frame = |us: i64| wave::to_frame(us.saturating_sub(origin).max(0) as u64);
            let first = document
                .words
                .partition_point(|word| frame(word.end_us) <= start);
            for word in &document.words[first..] {
                let word_start = frame(word.start_us);
                if word_start >= end {
                    break;
                }
                let word_end = frame(word.end_us);
                if word_start < start || word_end > end {
                    trace.partial = true;
                } else if word_end > word_start {
                    trace.text.push_str(&word.text);
                }
            }
        }
        Ok(trace)
    }

    fn timeline_text_target<'a>(
        snapshot: &Snapshot,
        sequence: &'a timeline::Sequence,
        target: &timeline::TextTarget,
    ) -> Result<(&'a timeline::Clip, usize)> {
        let clip = sequence
            .clips
            .iter()
            .find(|clip| clip.id == target.clip_id)
            .ok_or_else(|| Error::new("UNKNOWN_RANGE", "文字所在的片段已从当前序列移除。"))?;
        let asset = timeline::find_asset(&snapshot.assets, &clip.source_id)?;
        let stream = clip.stream.unwrap_or_else(|| {
            snapshot
                .draft
                .primary_streams
                .get(&asset.id)
                .copied()
                .unwrap_or(asset.media.primary_stream_index)
        });
        if !asset.aligned_streams.contains(&stream) {
            return Err(Error::new("ALIGNMENT_NOT_READY", "该片段没有可用文稿。"));
        }
        Ok((clip, stream))
    }

    fn timeline_word_start(
        clip: &timeline::Clip,
        word: &media::Word,
        origin: i64,
        target: &timeline::TextTarget,
    ) -> Result<u64> {
        let frame = |time: i64| wave::to_frame(time.saturating_sub(origin).max(0) as u64);
        let start = frame(word.start_us).max(clip.source_start_frame);
        let end = frame(word.end_us).min(clip.source_end_frame);
        if start >= end {
            return Err(Error::new("UNKNOWN_RANGE", "文字不在该片段的范围内。"));
        }
        if target
            .expected_start_frame
            .is_some_and(|value| value != start)
            || target.expected_end_frame.is_some_and(|value| value != end)
        {
            return Err(Error::new(
                "STALE_TEXT_RANGE",
                "所选文字的音频范围发生变化，请重新划选。",
            ));
        }
        Ok(start)
    }

    pub fn timeline_locate(
        &self,
        id: &str,
        stream: usize,
        word_id: &str,
    ) -> Result<timeline::LocateView> {
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let snapshot = Self::read(&transaction)?.current.with_routes();
        let asset = timeline::find_asset(&snapshot.assets, id)?;
        asset.track(stream)?;
        if !asset.aligned_streams.contains(&stream) {
            return Err(Error::new(
                "ALIGNMENT_NOT_READY",
                "该轨还没有可用的对齐文稿。",
            ));
        }
        let doc = Self::read_track_document(&transaction, id, stream)?;
        let word = doc
            .words
            .iter()
            .find(|word| word.id == word_id)
            .ok_or_else(|| Error::new("UNKNOWN_RANGE", "对齐文稿中没有这个文字 ID。"))?;
        let positions = snapshot
            .draft
            .project_sequence(&snapshot.assets)?
            .project_word(asset, stream, word);
        Ok(timeline::LocateView {
            revision: snapshot.revision,
            positions,
        })
    }
}
