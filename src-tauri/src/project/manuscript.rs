use super::{
    error::{Error, Result},
    history, manuscript_changes,
    model::Snapshot,
    render::{frame_to_us, render_request},
    store::{State, Store, check_revision},
};
use crate::{timeline, wave};
use rusqlite::Connection;
use std::{collections::BTreeMap, path::Path};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimelineDocument {
    sequence_id: &'static str,
    revision: u64,
    audio_revision: u64,
    change: u64,
    words: Vec<crate::editing::manuscript_projection::Word>,
    edit_traces: Vec<timeline::TraceView>,
    marks: Vec<crate::live::Mark>,
    timeline: timeline::TimelineView,
    can_undo: bool,
    can_redo: bool,
    desktop_can_undo: bool,
    desktop_can_redo: bool,
}

impl Store {
    pub fn timeline_document(&self) -> Result<serde_json::Value> {
        Ok(serde_json::to_value(self.timeline_document_view()?)?)
    }

    pub fn manuscript_traces(&self, id: Option<&str>) -> Result<serde_json::Value> {
        let snapshot = self.snapshot()?;
        let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
        let traces = sequence.projected_edit_traces();
        let mut entries = BTreeMap::new();
        for trace in traces {
            if let Some(key) = trace
                .review_id()
                .filter(|key| id.is_none_or(|id| id == *key))
                && (!entries.contains_key(key) || trace.has_deleted_text())
            {
                entries.insert(key.to_owned(), trace);
            }
        }
        if id.is_some() && entries.is_empty() {
            return Err(Error::new("TRACE_NOT_FOUND", "找不到当前剪辑痕迹。"));
        }
        let mut traces = entries.into_iter().collect::<Vec<_>>();
        traces.sort_by_key(|(_, trace)| trace.frame);
        let traces = traces
            .into_iter()
            .map(|(key, trace)| -> Result<_> {
                let mut value = serde_json::to_value(trace)?;
                value["id"] = key.into();
                Ok(value)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(
            serde_json::json!({"revision":snapshot.revision,"change":snapshot.change,
            "sampleRate":wave::RATE,"traces":traces}),
        )
    }

    pub fn timeline_document_json(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.timeline_document_view()?)?)
    }

    fn timeline_document_view(&self) -> Result<TimelineDocument> {
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let snapshot = Self::read(&transaction)?.current.with_routes();
        Self::timeline_document_from(&transaction, &snapshot)
    }

    pub fn manuscript(&self) -> Result<crate::manuscript::Manuscript> {
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let snapshot = Self::read(&transaction)?.current.with_routes();
        Ok(Self::manuscript_from(&transaction, &snapshot)?.bind_project(&self.0))
    }

    pub fn manuscript_info(&self) -> Result<serde_json::Value> {
        let mut connection = self.connect(false)?;
        let tx = connection.transaction()?;
        let snapshot = Self::read(&tx)?.current.with_routes();
        let mut info = Self::manuscript_from(&tx, &snapshot)?.info();
        let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
        info["durationMs"] = (frame_to_us(sequence.frame_count()) / 1000).into();
        info["transcription"] = Self::transcription_progress(&tx)?;
        info["projectId"] = crate::agent::identity(&self.0)?.into();
        Ok(info)
    }

    pub fn organize_manuscript(
        &self,
        revision: u64,
        change: u64,
        operations: Vec<crate::manuscript::Organize>,
    ) -> Result<Snapshot> {
        self.organize(revision, change, operations, None)
    }

    pub fn organize_manuscript_once(
        &self,
        revision: u64,
        change: u64,
        operations: Vec<crate::manuscript::Organize>,
        id: &str,
        identity: &str,
    ) -> Result<serde_json::Value> {
        self.organize(revision, change, operations, Some((id, identity)))?;
        self.manuscript_operation(id, Some(identity))?
            .ok_or_else(|| {
                Error::new(
                    "OPERATION_RECEIPT_MISSING",
                    "找不到整理回执，请核对工程版本后再继续。",
                )
            })
    }

    fn organize(
        &self,
        revision: u64,
        change: u64,
        operations: Vec<crate::manuscript::Organize>,
        operation: Option<(&str, &str)>,
    ) -> Result<Snapshot> {
        if operations.is_empty() {
            return Err(Error::new("EMPTY_EDIT", "请提供至少一项文稿整理操作。"));
        }
        let apply = |state: &mut State, transaction: &rusqlite::Transaction<'_>| {
            check_revision(&state.current, revision)?;
            if state.current.change != change {
                return Err(Error::new(
                    "STALE_TEXT_RANGE",
                    "文稿标记已更新，请重新读取后提交。",
                ));
            }
            let transcript = Self::manuscript_from(transaction, &state.current)?;
            let commands = operations
                .into_iter()
                .map(|operation| transcript.resolve(operation))
                .collect::<Result<Vec<_>>>()?;
            let original = state
                .current
                .draft
                .project_sequence(&state.current.assets)?
                .into_owned();
            let mut sequence = original.clone();
            let mut marked = false;
            for command in commands {
                marked |= Self::apply_timeline_command(
                    state,
                    transaction,
                    &mut sequence,
                    command,
                    revision,
                    "cli",
                    false,
                )?;
            }
            if sequence != original {
                // Materializing the implicit main sequence can leave playback identical.
                let unchanged_audio = original.same_audio(&sequence);
                let audio_revision = state.current.audio_revision();
                let mut next = state.current.draft.clone();
                next.main_sequence = Some(sequence);
                state.apply(next);
                if unchanged_audio {
                    state.current.audio_revision = Some(audio_revision);
                }
                return Ok(true);
            }
            if !marked && let Some(operation) = operation {
                manuscript_changes::record_receipt(transaction, &state.current, operation)?;
            }
            Ok(marked)
        };
        if operation.is_some() {
            self.write_main_edit("cli", operation, apply)
        } else {
            self.write_as("cli", apply)
        }
    }

    pub fn export_manuscript_selection(
        &self,
        selection: crate::manuscript::ExportSelection,
        output: &Path,
    ) -> Result<u64> {
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let snapshot = Self::read(&transaction)?.current.with_routes();
        check_manuscript_version(&snapshot, selection.base_revision, selection.base_change)?;
        let transcript = Self::manuscript_from(&transaction, &snapshot)?;
        let range = transcript.quote_range(&selection.at)?;
        let plan = snapshot.draft.project_sequence(&snapshot.assets)?.plan(
            crate::pcm_cache::directory(&self.0),
            &snapshot,
            &crate::playback::PlayRequest {
                revision: snapshot.revision,
                audio_revision: None,
                start_us: frame_to_us(range.start),
                end_us: Some(frame_to_us(range.end)),
                stream: None,
                original: false,
            },
        )?;
        transaction.commit()?;
        wave::render_wav(&plan, output, true)
    }

    pub fn patch_manuscript(
        &self,
        patch: crate::manuscript::Patch,
        check: bool,
        apply_plan: Option<&str>,
        output: Option<&Path>,
    ) -> Result<serde_json::Value> {
        use sha2::{Digest, Sha256};
        if patch.operations.is_empty()
            || (check && (apply_plan.is_some() || output.is_some()))
            || (apply_plan.is_some() && output.is_some())
        {
            return Err(Error::new(
                "INVALID_ARGUMENT",
                "请提供至少一项剪辑操作。试听文件在预览时生成。",
            ));
        }
        let validate = |snapshot: &Snapshot| {
            check_manuscript_version(snapshot, patch.base_revision, patch.base_change)
        };
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(
            &self.0.canonicalize().unwrap_or_else(|_| self.0.clone()),
        )?);
        hash.update(crate::agent::identity(&self.0)?);
        hash.update(serde_json::to_vec(&patch)?);
        let mut fingerprint = String::with_capacity(64);
        for byte in hash.finalize() {
            use std::fmt::Write;
            write!(fingerprint, "{byte:02x}").expect("writing to String succeeds");
        }

        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let mut snapshot = Self::read(&transaction)?.current.with_routes();
        validate(&snapshot)?;
        if apply_plan.is_some_and(|plan| plan != fingerprint) {
            return Err(Error::new(
                "PLAN_MISMATCH",
                "补丁与已预览的剪辑意向不同，请重新预览。",
            ));
        }
        let mut sequence = snapshot
            .draft
            .project_sequence(&snapshot.assets)?
            .into_owned();
        let cache = crate::pcm_cache::directory(&self.0);
        let audition = |sequence: &timeline::Sequence, snapshot: &Snapshot, frame: u64| {
            let context = wave::RATE * 3;
            let start = frame.saturating_sub(context);
            let end = frame.saturating_add(context).min(sequence.frame_count());
            let request = render_request(
                snapshot.revision,
                Some((frame_to_us(start), frame_to_us(end))),
                None,
            )?;
            sequence.plan(cache.clone(), snapshot, &request)
        };
        let mut changes = Vec::with_capacity(patch.operations.len());
        let mut previews = Vec::new();
        let mut documents = BTreeMap::new();
        let before_ms = frame_to_us(sequence.frame_count()) / 1000;
        let mut transcript = Self::manuscript_from(&transaction, &snapshot)?;
        let mut issues = Vec::new();
        let mut incremental = false;
        for (index, operation) in patch.operations.iter().enumerate() {
            if incremental && operation.scoped() {
                transcript = Self::manuscript_from(&transaction, &snapshot)?;
                incremental = false;
            }
            let mut edit = match transcript.resolve_patch(operation, sequence.frame_count()) {
                Ok(edit) => edit,
                Err(err) if check => {
                    issues.push(
                        serde_json::json!({"index":index,"code":err.code,"message":err.message}),
                    );
                    continue;
                }
                Err(err) => return Err(err),
            };
            let original = output
                .map(|_| audition(&sequence, &snapshot, edit.before_frame))
                .transpose()?;
            let moved = match &edit.command {
                timeline::EditCommand::MoveRange { start, end, before } => {
                    Some((*start, *end, *before))
                }
                _ => None,
            };
            let cuts = match &edit.command {
                timeline::EditCommand::DeleteRanges { ranges } => ranges.clone(),
                _ => Vec::new(),
            };
            let old_frames = sequence.frame_count();
            let mut next = sequence.clone();
            let first_trace = next.trace_count();
            if let Err(err) = next.edit(edit.command, snapshot.revision, |seq, range| {
                Self::describe_timeline_range(&transaction, &snapshot, &mut documents, seq, range)
            }) {
                if !check {
                    return Err(err);
                }
                issues
                    .push(serde_json::json!({"index":index,"code":err.code,"message":err.message}));
                continue;
            }
            if let Some(reason) = operation.reason() {
                next.explain_traces(first_trace, reason);
                edit.change["reason"] = reason.into();
            }
            sequence = next;
            if let Some(original) = original {
                previews.push((original, audition(&sequence, &snapshot, edit.after_frame)?));
            }
            snapshot.draft.main_sequence = Some(sequence.clone());
            incremental = transcript.advance_deletions(&cuts);
            if !incremental {
                transcript = Self::manuscript_from(&transaction, &snapshot)?;
            }
            let (left, right) = transcript.context(edit.after_frame);
            edit.change["index"] = index.into();
            edit.change["left"] = left.into();
            edit.change["right"] = right.into();
            edit.change["removedMs"] =
                (frame_to_us(old_frames.saturating_sub(sequence.frame_count())) / 1000).into();
            let mut removed = 0;
            let joins = cuts
                .iter()
                .map(|cut| {
                    let (left, right) = transcript.context(cut.start - removed);
                    removed += cut.end - cut.start;
                    serde_json::json!({"left":left,"right":right})
                })
                .collect::<Vec<_>>();
            if let Some((start, end, destination)) = moved {
                let len = end - start;
                let origin = if destination < start { end } else { start };
                edit.change["joins"] = [origin, edit.after_frame, edit.after_frame + len]
                    .map(|frame| {
                        let (left, right) = transcript.context(frame);
                        serde_json::json!({"left":left,"right":right})
                    })
                    .into();
            } else {
                edit.change["joins"] = joins.into();
            }
            changes.push(edit.change);
        }
        let after_ms = frame_to_us(sequence.frame_count()) / 1000;
        transaction.commit()?;
        if let Some(directory) = output {
            std::fs::create_dir(directory)
                .map_err(|error| Error::new("OUTPUT_IO", error.to_string()))?;
            for (index, (original, edited)) in previews.into_iter().enumerate() {
                let before = directory.join(format!("{:02}-before.wav", index + 1));
                let after = directory.join(format!("{:02}-after.wav", index + 1));
                wave::render_wav(&original, &before, true)?;
                wave::render_wav(&edited, &after, true)?;
                changes[index]["audio"] = serde_json::json!({"original":before,"edited":after});
            }
        }
        let snapshot = if apply_plan.is_some() {
            self.write_as("cli", |state, _| {
                validate(&state.current)?;
                state.apply(snapshot.draft);
                Ok(true)
            })?
        } else {
            snapshot
        };
        Ok(
            serde_json::json!({"plan":(!check).then_some(fingerprint),"total":patch.operations.len(),"ready":changes.len(),"blocked":issues.len(),"issues":issues,"beforeMs":before_ms,"afterMs":after_ms,"revision":snapshot.revision,"change":snapshot.change,
            "applied":apply_plan.is_some(),"changes":changes}),
        )
    }

    fn timeline_document_from(
        transaction: &Connection,
        snapshot: &Snapshot,
    ) -> Result<TimelineDocument> {
        let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
        let (desktop_can_undo, desktop_can_redo) = history::availability(transaction, true)?;
        let projected = Self::project_document(transaction, snapshot, &sequence)?;
        Ok(TimelineDocument {
            sequence_id: timeline::MAIN_SEQUENCE_ID,
            revision: snapshot.revision,
            audio_revision: snapshot.audio_revision(),
            change: snapshot.change,
            words: projected.words,
            edit_traces: sequence.projected_edit_traces(),
            marks: projected.marks,
            timeline: timeline::TimelineView::new(snapshot, &sequence, None),
            can_undo: snapshot.can_undo,
            can_redo: snapshot.can_redo,
            desktop_can_undo,
            desktop_can_redo,
        })
    }

    pub(super) fn project_document(
        connection: &Connection,
        snapshot: &Snapshot,
        sequence: &timeline::Sequence,
    ) -> Result<crate::editing::manuscript_projection::Projection> {
        crate::editing::manuscript_projection::project(
            sequence,
            &snapshot.assets,
            &snapshot.draft.primary_streams,
            None,
            |id, stream| {
                Self::aligned_track_document(connection, snapshot, id, stream)
                    .map(std::sync::Arc::new)
            },
        )
    }

    fn manuscript_from(
        connection: &Connection,
        snapshot: &Snapshot,
    ) -> Result<crate::manuscript::Manuscript> {
        let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
        let projection = Self::project_document(connection, snapshot, &sequence)?;
        Ok(crate::manuscript::Manuscript::from_document(
            snapshot.revision,
            snapshot.change,
            projection,
        ))
    }
}

fn check_manuscript_version(state: &Snapshot, revision: u64, change: u64) -> Result<()> {
    check_revision(state, revision)?;
    if state.change != change {
        return Err(Error::new(
            "STALE_TEXT_RANGE",
            "文稿已更新，请重新读取并确认修改。",
        ));
    }
    Ok(())
}
