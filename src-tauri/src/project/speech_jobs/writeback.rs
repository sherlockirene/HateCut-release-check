//! Publish finished model results against the current project in one transaction.
//! The worker and queue never hold this write transaction during inference.
use super::super::{history, speech_delta, store::State, track_documents::TRACK_DOCUMENTS};
use super::{
    AlignmentStatus, Chunk, CueIssue, Cues, Error, Profiles, Range, Refinement, Result,
    SpeechEvent, Store, TrackDocument, Word, enqueue_refinement, params, pipeline, seams,
    source_key, transcription, wave,
};

// Preserve all source anchors, expanding existing range marks to the newly located letters.
fn replace_cue(doc: &mut TrackDocument, cue: &Word, replacement: Vec<Word>) -> bool {
    let Some(index) = doc.words.iter().position(|word| word == cue) else {
        return false;
    };
    if index
        .checked_sub(1)
        .is_some_and(|previous| doc.words[previous].end_us > replacement[0].start_us)
        || doc
            .words
            .get(index + 1)
            .is_some_and(|next| next.start_us < replacement.last().unwrap().end_us)
    {
        return false;
    }
    let ids: Vec<_> = replacement.iter().map(|word| word.id.clone()).collect();
    if replacement[1..]
        .iter()
        .any(|word| doc.words.iter().any(|existing| existing.id == word.id))
    {
        return false;
    }
    for mark in &mut doc.marks {
        if let Some(at) = mark.anchor.ids.iter().position(|id| id == &cue.id) {
            mark.anchor.ids.splice(at..=at, ids.iter().cloned());
        }
    }
    for heading in &mut doc.outline {
        if heading.last_word_id == cue.id {
            heading.last_word_id.clone_from(ids.last().unwrap());
        }
    }
    doc.words.splice(index..=index, replacement);
    true
}

pub(super) fn publish_refinement(
    state: &mut State,
    tx: &rusqlite::Transaction<'_>,
    asset_id: &str,
    stream: usize,
    doc: &mut TrackDocument,
    cue: &Word,
    words: Vec<Word>,
) -> Result<bool> {
    let new_start = words[0].start_us;
    let previous_marks = doc.marks.clone();
    if !replace_cue(doc, cue, words) {
        return Ok(false);
    }
    history::refine_mark_anchors(tx, asset_id, stream, &previous_marks, &doc.marks)?;
    let asset = crate::timeline::find_asset(&state.current.assets, asset_id)?;
    let origin = asset.media.start_us.unwrap_or(0);
    let primary = state
        .current
        .draft
        .primary_streams
        .get(asset_id)
        .copied()
        .unwrap_or(asset.media.primary_stream_index);
    let old_frame = wave::to_frame(cue.start_us.saturating_sub(origin).max(0) as u64);
    let new_frame = wave::to_frame(new_start.saturating_sub(origin).max(0) as u64);
    let sequences = state
        .current
        .draft
        .source_sequences
        .get_mut(asset_id)
        .into_iter()
        .chain(state.current.draft.main_sequence.iter_mut());
    for sequence in sequences {
        let keys = sequence
            .clips
            .iter()
            .filter(|clip| clip.source_id == asset_id && clip.stream.unwrap_or(primary) == stream)
            .map(|clip| sequence.structure_key(clip, &cue.id))
            .collect::<Vec<_>>();
        for key in keys {
            if let Some(entry) = sequence.structure.get_mut(&key)
                && entry.source_frame == old_frame
            {
                entry.source_frame = new_frame;
            }
        }
    }
    Ok(true)
}

fn publish_joined_refinements(
    state: &mut State,
    tx: &rusqlite::Transaction<'_>,
    asset: &str,
    stream: usize,
    doc: &mut TrackDocument,
    mut pair: [Refinement; 2],
) -> Result<bool> {
    if pair[0].1.last().unwrap().end_us > pair[1].0.start_us {
        pair.swap(0, 1);
    }
    // Validate both replacements before touching the stored document or its anchors.
    let mut probe = doc.clone();
    if !pair
        .iter()
        .all(|(cue, words)| replace_cue(&mut probe, cue, words.clone()))
    {
        return Ok(false);
    }
    for (cue, words) in pair {
        if !publish_refinement(state, tx, asset, stream, doc, &cue, words)? {
            return Err(Error::new(
                "SPEECH_STALE_CUE",
                "字幕边界已改变，请重新对齐。",
            ));
        }
    }
    Ok(true)
}

impl Store {
    #[expect(
        clippy::too_many_arguments,
        reason = "keep revision, window ownership and publish callback explicit at the transaction boundary"
    )]
    pub(super) fn commit_transcription(
        &self,
        chunk: &Chunk,
        profiles: &Profiles,
        output: transcription::Transcription,
        version: i64,
        window: Range<u64>,
        annotate: bool,
        emit: &dyn Fn(SpeechEvent),
    ) -> Result<bool> {
        let transcription::Transcription {
            inferred,
            emotion,
            mut review,
        } = output;
        let planned = version != 0;
        let mut changed = false;
        let snapshot = self.write_transaction(|state, tx| {
            let running: bool = tx.query_row(
                "SELECT status='running' FROM speech_chunks WHERE id=?1",
                [chunk.id],
                |row| row.get(0),
            )?;
            if !running {
                return Ok(false);
            }
            let asset = crate::timeline::find_asset(&state.current.assets, &chunk.asset)?;
            if source_key(asset)? != chunk.source {
                return Err(Error::new(
                    "SPEECH_STALE_SOURCE",
                    "源素材已改变，旧结果未保存。",
                ));
            }
            let mut document = if asset.aligned_streams.contains(&chunk.stream) {
                Self::read_track_document(tx, &chunk.asset, chunk.stream)?
            } else {
                TrackDocument {
                    words: vec![],
                    emotions: vec![],
                    marks: vec![],
                    outline: vec![],
                    structure: vec![],
                }
            };
            let prior = speech_delta::capture(
                &document,
                inferred
                    .iter()
                    .map(|w| (w.start_us, w.end_us))
                    .chain(emotion.iter().map(|e| (e.start_us, e.end_us))),
            );
            let mut published = Vec::new();
            let mut conflicts = 0;
            if planned {
                tx.execute(
                    "DELETE FROM speech_asr_conflicts WHERE chunk=?1",
                    [chunk.id],
                )?;
            }
            for cue in inferred {
                let index = document
                    .words
                    .partition_point(|word| word.end_us <= cue.start_us);
                if let Some(existing) = document
                    .words
                    .get(index)
                    .filter(|word| word.start_us < cue.end_us)
                {
                    if planned {
                        if !seams::same_occurrence(
                            &cue.text,
                            cue.start_us..cue.end_us,
                            &existing.text,
                            existing.start_us..existing.end_us,
                        ) {
                            tx.execute(
                                "INSERT INTO speech_asr_conflicts VALUES (?1,?2,?3)",
                                params![chunk.id, cue.id, serde_json::to_string(&cue)?],
                            )?;
                            conflicts += 1;
                        }
                    } else {
                        review = true;
                    }
                    continue;
                }
                document.words.insert(index, cue.clone());
                published.push(cue);
            }
            let annotated = (annotate || !published.is_empty())
                && emotion.is_some_and(|label| {
                    let index = document
                        .emotions
                        .partition_point(|existing| existing.end_us <= label.start_us);
                    if document
                        .emotions
                        .get(index)
                        .is_some_and(|existing| existing.start_us < label.end_us)
                        || !document
                            .words
                            .get(
                                document
                                    .words
                                    .partition_point(|word| word.end_us <= label.start_us),
                            )
                            .is_some_and(|word| word.start_us < label.end_us)
                    {
                        return false;
                    }
                    document.emotions.insert(index, label);
                    true
                });
            changed = !published.is_empty() || annotated;
            if changed {
                state.speech = prior.and_then(|p| p.finish(&chunk.asset, chunk.stream, &document));
            }
            if annotate && annotated {
                asset.validate_document(chunk.stream, &document)?;
                tx.execute(
                    "UPDATE track_documents SET data=?3 WHERE asset_id=?1 AND stream=?2",
                    params![
                        chunk.asset,
                        chunk.stream as i64,
                        serde_json::to_string(&document)?
                    ],
                )?;
            }
            if !published.is_empty() {
                Self::save_speech_document(state, tx, chunk, &document)?;
                let alignment_chunk = Chunk {
                    start: if version >= 2 {
                        chunk.start
                    } else {
                        window.start
                    },
                    end: if version >= 2 { chunk.end } else { window.end },
                    asset: chunk.asset.clone(),
                    stream: chunk.stream,
                    source: chunk.source.clone(),
                    id: chunk.id,
                    cues: Cues(Vec::new()),
                };
                if profiles.punctuate.is_some() {
                    let asset = crate::timeline::find_asset(&state.current.assets, &chunk.asset)?;
                    Self::queue_asr_punctuation(tx, asset, chunk, &published)?;
                }
                enqueue_refinement(tx, &alignment_chunk, published)?;
            }
            let error = if conflicts > 0 {
                Some("转写接缝时间重叠且文字不同，已保留原有文稿和待核对结果。")
            } else {
                review.then_some("部分转写时间无效或与已有文稿重叠。")
            };
            tx.execute(
                "UPDATE speech_chunks SET status=?2,error=?3,model=?4 WHERE id=?1",
                params![
                    chunk.id,
                    if conflicts > 0 || review && !changed {
                        "review"
                    } else {
                        "done"
                    },
                    error,
                    profiles.transcribe.model
                ],
            )?;
            Ok(changed)
        })?;
        if changed {
            emit(SpeechEvent::TranscriptSaved {
                change: snapshot.change,
                revision: snapshot.revision,
            });
        }
        Ok(changed)
    }

    pub(super) fn commit_alignment(
        &self,
        chunk: &Chunk,
        model: &str,
        draft: pipeline::AlignmentDraft,
        changes: &[(Word, Word)],
        emit: &dyn Fn(SpeechEvent),
    ) -> Result<bool> {
        let pipeline::AlignmentDraft {
            mut pending,
            mut replacements,
            mut joined,
            mut issues,
            alignment_error,
            mut review,
            mixed_transcript,
            origin,
        } = draft;
        if !changes.is_empty() {
            for r in replacements.iter_mut().chain(joined.iter_mut().flatten()) {
                pipeline::merge(r, changes);
            }
            for cue in &mut pending {
                if let Some((_, updated)) = changes.iter().find(|(w, _)| w == cue) {
                    *cue = updated.clone();
                }
            }
        }
        let cues = &pending;
        let mut published = false;
        let snapshot = self.write_transaction(|state, tx| {
            let running: bool = tx.query_row(
                "SELECT status='running' FROM speech_chunks WHERE id=?1",
                [chunk.id],
                |row| row.get(0),
            )?;
            if !running {
                return Ok(false);
            }
            let asset = state
                .current
                .assets
                .iter()
                .find(|item| item.id == chunk.asset)
                .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))?;
            if source_key(asset)? != chunk.source {
                return Err(Error::new(
                    "SPEECH_STALE_SOURCE",
                    "源素材已改变，旧结果未保存。",
                ));
            }
            let mut doc = Self::read_track_document(tx, &chunk.asset, chunk.stream)?;
            let mut changed = false;
            let asset_id = asset.id.clone();
            let prior = speech_delta::capture(
                &doc,
                replacements
                    .iter()
                    .chain(joined.iter().flatten())
                    .flat_map(|(cue, words)| std::iter::once(cue).chain(words.iter()))
                    .map(|w| (w.start_us, w.end_us)),
            );
            for pair in joined {
                if publish_joined_refinements(state, tx, &asset_id, chunk.stream, &mut doc, pair)? {
                    changed = true;
                } else {
                    review = true;
                }
            }
            for (cue, replacement) in replacements {
                let old = cue.clone();
                if publish_refinement(
                    state,
                    tx,
                    &asset_id,
                    chunk.stream,
                    &mut doc,
                    &old,
                    replacement,
                )? {
                    changed = true;
                } else if doc.words.contains(&cue) {
                    issues.insert(
                        cue.id.clone(),
                        CueIssue::TimeBounds(
                            "保存时检测到对齐位置与相邻字幕重叠，或字幕锚点已被占用。".into(),
                        ),
                    );
                    review = true;
                }
            }
            if changed {
                Self::save_speech_document(state, tx, chunk, &doc)?;
                state.speech = prior.and_then(|p| p.finish(&chunk.asset, chunk.stream, &doc));
            }
            tx.execute("DELETE FROM speech_cue_failures WHERE chunk=?1", [chunk.id])?;
            for cue in cues.iter().filter(|cue| doc.words.contains(cue)) {
                let (code, reason) = if let Some(issue) = issues.get(&cue.id) {
                    issue.detail(origin)
                } else if let Some(error) = alignment_error.as_ref() {
                    ("model_error", error.message.clone())
                } else {
                    CueIssue::UnitMismatch.detail(origin)
                };
                tx.execute(
                    "INSERT INTO speech_cue_failures VALUES (?1,?2,?3,?4)",
                    params![chunk.id, cue.id, code, reason],
                )?;
            }
            let reason = alignment_error
                .as_ref()
                .map(|error| error.message.as_str())
                .or_else(|| {
                    review.then_some(if mixed_transcript {
                        "部分字幕含当前对齐模型不支持的文字，或未通过时间校验。"
                    } else {
                        "部分字幕未通过字序或时间边界校验。"
                    })
                });
            tx.execute(
                "UPDATE speech_chunks SET status=?2,error=?3,model=?4 WHERE id=?1",
                params![
                    chunk.id,
                    if review { "review" } else { "done" },
                    reason,
                    model
                ],
            )?;
            published = changed;
            Ok(changed)
        })?;
        if published {
            emit(SpeechEvent::AlignmentSaved {
                change: snapshot.change,
                revision: snapshot.revision,
            });
            crate::perf::timeline::marker("align");
        }
        Ok(published)
    }

    pub(super) fn save_speech_document(
        state: &mut State,
        tx: &rusqlite::Transaction<'_>,
        chunk: &Chunk,
        doc: &TrackDocument,
    ) -> Result<()> {
        let asset = state
            .current
            .assets
            .iter_mut()
            .find(|asset| asset.id == chunk.asset)
            .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))?;
        asset.validate_document(chunk.stream, doc)?;
        tx.execute_batch(TRACK_DOCUMENTS)?;
        tx.execute(
            "INSERT INTO track_documents VALUES (?1,?2,?3)
                    ON CONFLICT(asset_id,stream) DO UPDATE SET data=excluded.data",
            params![
                chunk.asset,
                chunk.stream as i64,
                serde_json::to_string(doc)?
            ],
        )?;
        if !asset.aligned_streams.contains(&chunk.stream) {
            asset.aligned_streams.push(chunk.stream);
            asset.aligned_streams.sort_unstable();
        }
        asset.alignment_status = if asset.aligned_streams.len() == asset.media.tracks.len() {
            AlignmentStatus::Ready
        } else {
            AlignmentStatus::Partial
        };
        state.current.revision += 1;
        Ok(())
    }
}
