use super::{
    error::{Error, Result},
    history,
    model::Snapshot,
    store::Store,
};
use crate::{
    editing::manuscript_projection::{self, SourceWindows},
    timeline::{Sequence, TimelineView},
    wave::Range,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};

const REPLAY_LIMIT: u64 = 128;

pub(super) fn initialize(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS manuscript_changes (change_no INTEGER PRIMARY KEY, payload TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS manuscript_operations (id TEXT PRIMARY KEY, identity BLOB NOT NULL, receipt TEXT NOT NULL);"
    )?;
    Ok(())
}

fn identity_digest(identity: &str) -> [u8; 32] {
    Sha256::digest(identity.as_bytes()).into()
}

fn installed(connection: &Connection) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='manuscript_changes')",
        [],
        |row| row.get(0),
    )?)
}

pub(super) fn receipt(
    connection: &Connection,
    id: &str,
    identity: Option<&str>,
) -> Result<Option<Value>> {
    if id.is_empty() || id.len() > 128 {
        return Err(Error::new(
            "INVALID_OPERATION_ID",
            "操作编号须为 1 至 128 字节。",
        ));
    }
    if !installed(connection)? {
        return Ok(None);
    }
    let row = connection
        .query_row(
            "SELECT identity,receipt FROM manuscript_operations WHERE id=?1",
            [id],
            |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((saved, value)) = row else {
        return Ok(None);
    };
    if identity.is_some_and(|expected| saved != identity_digest(expected)) {
        return Err(Error::new(
            "OPERATION_ID_CONFLICT",
            "这个操作编号已用于另一次编辑。",
        ));
    }
    Ok(Some(serde_json::from_str(&value)?))
}

pub(super) fn record_receipt(
    transaction: &Transaction<'_>,
    after: &Snapshot,
    (id, identity): (&str, &str),
) -> Result<()> {
    initialize(transaction)?;
    let receipt = json!({"revision":after.revision,"audioRevision":after.audio_revision(),"change":after.change});
    transaction.execute(
        "INSERT INTO manuscript_operations VALUES(?1,?2,?3)",
        params![
            id,
            identity_digest(identity).as_slice(),
            receipt.to_string()
        ],
    )?;
    Ok(())
}

pub(super) fn record(
    transaction: &Transaction<'_>,
    before: &Snapshot,
    after: &Snapshot,
    operation: Option<(&str, &str)>,
) -> Result<()> {
    if let Some(operation) = operation {
        record_receipt(transaction, after, operation)?;
    } else {
        initialize(transaction)?;
    }
    let old = before.draft.project_sequence(&before.assets)?;
    let new = after.draft.project_sequence(&after.assets)?;
    if before.audio_revision() == after.audio_revision()
        || before.draft.primary_streams != after.draft.primary_streams
        || before.draft.track_structure != after.draft.track_structure
        || old.structure != new.structure
        || old.mutes != new.mutes
    {
        return Ok(());
    }
    let Some(windows) = edit_windows(&old, &new) else {
        return Ok(());
    };
    let mut documents = BTreeMap::new();
    let mut project = |snapshot: &Snapshot, sequence: &Sequence| {
        manuscript_projection::project(
            sequence,
            &snapshot.assets,
            &snapshot.draft.primary_streams,
            Some(&windows),
            |asset, stream| {
                let key = (asset.to_owned(), stream);
                if let Some(document) = documents.get(&key) {
                    return Ok(Arc::clone(document));
                }
                let document = Arc::new(Store::aligned_track_document(
                    transaction,
                    snapshot,
                    asset,
                    stream,
                )?);
                documents.insert(key, Arc::clone(&document));
                Ok(document)
            },
        )
    };
    let prior = project(before, &old)?;
    let next = project(after, &new)?;
    let (undo, redo) = history::availability(transaction, true)?;
    let payload = json!({
        "baseChange": before.change, "change": after.change,
        "revision":after.revision, "audioRevision":after.audio_revision(),
        "timeline": TimelineView::new(after, &new, None), "editTraces": new.projected_edit_traces(),
        "canUndo": after.can_undo, "canRedo": after.can_redo, "desktopCanUndo": undo, "desktopCanRedo": redo,
        "remove":prior.words.iter().map(|word| &word.id).collect::<Vec<_>>(),
        "words":next.words, "marks":next.marks,
    });
    append(transaction, after, payload)
}

pub(super) fn append(
    transaction: &Transaction<'_>,
    after: &Snapshot,
    payload: Value,
) -> Result<()> {
    transaction.execute(
        "INSERT INTO manuscript_changes VALUES(?1,?2)",
        params![after.change as i64, payload.to_string()],
    )?;
    transaction.execute(
        "DELETE FROM manuscript_changes WHERE change_no<=?1",
        [after.change.saturating_sub(REPLAY_LIMIT) as i64],
    )?;
    Ok(())
}

fn edit_windows(old: &Sequence, new: &Sequence) -> Option<SourceWindows> {
    // Text ripple deletion and its inverse preserve the order of all retained samples.
    // Any geometry involving both removal and addition uses a fresh snapshot.
    let mut events = BTreeMap::<_, BTreeMap<u64, (i32, i32)>>::new();
    for (sequence, prior) in [(old, true), (new, false)] {
        for clip in &sequence.clips {
            let positions = events
                .entry((
                    sequence.root(clip).into(),
                    clip.source_id.clone(),
                    clip.stream,
                ))
                .or_default();
            for (frame, change) in [(clip.source_start_frame, 1), (clip.source_end_frame, -1)] {
                let entry = positions.entry(frame).or_default();
                if prior {
                    entry.0 += change;
                } else {
                    entry.1 += change;
                }
            }
        }
    }
    let mut added = false;
    let mut removed = false;
    let mut windows = SourceWindows::new();
    for (key, positions) in events {
        let (mut old_count, mut new_count, mut last) = (0, 0, 0);
        for (frame, (old_delta, new_delta)) in positions {
            if old_count > 1 || new_count > 1 {
                return None;
            }
            if last < frame && old_count != new_count {
                added |= new_count > old_count;
                removed |= old_count > new_count;
                let list = windows.entry(key.clone()).or_default();
                if let Some(tail) = list.last_mut().filter(|tail| tail.end == last) {
                    tail.end = frame;
                } else {
                    list.push(Range {
                        start: last,
                        end: frame,
                    });
                }
            }
            (old_count, new_count, last) = (old_count + old_delta, new_count + new_delta, frame);
        }
    }
    if added == removed {
        return None;
    }
    // Detect geometry/history operations that also reorder the common source runs.
    let common = |sequence: &Sequence| {
        type SourceRun = ((String, String, Option<usize>), Range);
        let mut runs: Vec<SourceRun> = Vec::new();
        for clip in &sequence.clips {
            let key = (
                sequence.root(clip).into(),
                clip.source_id.clone(),
                clip.stream,
            );
            let mut start = clip.source_start_frame;
            let end = clip.source_end_frame;
            let mut append = |from, to| {
                if from >= to {
                    return;
                }
                if let Some((_, tail)) = runs
                    .last_mut()
                    .filter(|(prior, tail)| *prior == key && tail.end == from)
                {
                    tail.end = to;
                } else {
                    runs.push((
                        key.clone(),
                        Range {
                            start: from,
                            end: to,
                        },
                    ));
                }
            };
            for window in windows.get(&key).into_iter().flatten() {
                if window.end <= start {
                    continue;
                }
                if window.start >= end {
                    break;
                }
                append(start, window.start.min(end));
                start = start.max(window.end);
            }
            append(start, end);
        }
        runs
    };
    if common(old) != common(new) {
        return None;
    }
    // A previously partial word can have a clip-based ID. Include endpoints of all
    // changed clips so an undo restores those IDs even outside the deleted interval.
    let old_clips: BTreeMap<_, _> = old.clips.iter().map(|clip| (&clip.id, clip)).collect();
    let new_clips: BTreeMap<_, _> = new.clips.iter().map(|clip| (&clip.id, clip)).collect();
    for (sequence, other) in [(old, &new_clips), (new, &old_clips)] {
        for clip in &sequence.clips {
            if other.get(&clip.id).is_some_and(|other| *other == clip) {
                continue;
            }
            let key = (
                sequence.root(clip).into(),
                clip.source_id.clone(),
                clip.stream,
            );
            let list = windows.entry(key).or_default();
            for frame in [clip.source_start_frame, clip.source_end_frame] {
                list.push(Range {
                    start: frame,
                    end: frame,
                });
            }
        }
    }
    for ranges in windows.values_mut() {
        ranges.sort_unstable_by_key(|range| range.start);
    }
    Some(windows)
}

impl Store {
    pub fn manuscript_operation(&self, id: &str, identity: Option<&str>) -> Result<Option<Value>> {
        receipt(&self.connect(false)?, id, identity)
    }

    pub fn manuscript_changes(&self, after: u64) -> Result<Value> {
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let current =
            transaction.query_row("SELECT change_no FROM project WHERE id=1", [], |row| {
                row.get::<_, i64>(0)
            })? as u64;
        if current == after {
            return Ok(json!({"reset":false,"changes":[]}));
        }
        if after > current || current - after > REPLAY_LIMIT || !installed(&transaction)? {
            return Ok(json!({"reset":true,"changes":[]}));
        }
        let mut statement = transaction.prepare(
            "SELECT payload FROM manuscript_changes WHERE change_no>?1 ORDER BY change_no",
        )?;
        let changes = statement
            .query_map([after as i64], |row| row.get::<_, String>(0))?
            .map(|row| -> Result<Value> { Ok(serde_json::from_str(&row?)?) })
            .collect::<Result<Vec<_>>>()?;
        if changes.len() as u64 != current - after
            || changes.iter().enumerate().any(|(index, patch)| {
                let base = after + index as u64;
                patch["baseChange"] != base || patch["change"] != base + 1
            })
        {
            return Ok(json!({"reset":true,"changes":[]}));
        }
        Ok(json!({"reset":false,"changes":changes}))
    }
}
