//! An optional, bounded replay record. Source documents are always committed first in
//! the same transaction; absence of a replay row means "request a fresh snapshot".
use super::{error::Result, history, manuscript_changes, model::Snapshot};
use crate::{
    editing::manuscript_projection::{self, SourceWindows},
    media::{TrackDocument, Word},
    timeline::TimelineView,
    wave::{self, Range},
};
use rusqlite::Transaction;
use serde_json::json;
use std::sync::Arc;

const MAX_WORDS: usize = 512;

pub(super) struct Before {
    start: i64,
    end: i64,
    words: Vec<Word>,
}

pub(super) struct Change {
    asset: String,
    stream: usize,
    prior: Vec<Word>,
    next: TrackDocument,
}

fn slice(doc: &TrackDocument, start: i64, end: i64) -> Option<Vec<Word>> {
    // Structural anchors can change outside the audio window (e.g. a heading
    // attached to a cue that has split). Never make up a partial anchor list.
    if !doc.marks.is_empty() || !doc.outline.is_empty() || !doc.structure.is_empty() {
        return None;
    }
    let a = doc.words.partition_point(|w| w.end_us <= start);
    let b = doc.words.partition_point(|w| w.start_us < end);
    let words = doc.words.get(a..b)?;
    if words.len() > MAX_WORDS
        || words
            .iter()
            .any(|w| !w.character_timed && w.id.contains(":speech:"))
    {
        return None;
    }
    Some(words.to_vec())
}

pub(super) fn capture(
    doc: &TrackDocument,
    spans: impl Iterator<Item = (i64, i64)>,
) -> Option<Before> {
    let (start, end) = spans.reduce(|(a, b), (x, y)| (a.min(x), b.max(y)))?;
    Some(Before {
        start,
        end,
        words: slice(doc, start, end)?,
    })
}

impl Before {
    pub(super) fn finish(self, id: &str, stream: usize, doc: &TrackDocument) -> Option<Change> {
        let words = slice(doc, self.start, self.end)?;
        let start = words.first().map_or(self.start, |w| w.start_us);
        let end = words.last().map_or(self.end, |w| w.end_us);
        let emotions = doc
            .emotions
            .iter()
            .filter(|e| e.end_us > start && e.start_us < end)
            .cloned()
            .collect();
        Some(Change {
            asset: id.into(),
            stream,
            prior: self.words,
            next: TrackDocument {
                words,
                emotions,
                marks: vec![],
                outline: vec![],
                structure: vec![],
            },
        })
    }
}

// Whole-document clients (including track put-document) have no declared span.
// Compare both ends exactly; wide replacements take the normal reset route.
pub(super) fn replacement(
    id: &str,
    stream: usize,
    prior: &TrackDocument,
    next: &TrackDocument,
) -> Option<Change> {
    let prefix = prior
        .words
        .iter()
        .zip(&next.words)
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (&prior.words[prefix..], &next.words[prefix..]);
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let changed = old[..old.len() - suffix]
        .iter()
        .chain(&new[..new.len() - suffix]);
    capture(prior, changed.map(|w| (w.start_us, w.end_us)))?.finish(id, stream, next)
}

impl Change {
    pub(super) fn record(self, tx: &Transaction<'_>, snapshot: &Snapshot) -> Result<()> {
        let after = &snapshot.clone().with_routes();
        let seq = after.draft.project_sequence(&after.assets)?;
        if !after.draft.track_structure.is_empty()
            || !seq.structure.is_empty()
            || !seq.mutes.is_empty()
            || seq.clips.len() != 1
        {
            return Ok(());
        }
        let clip = &seq.clips[0];
        let Some(asset) = after.assets.iter().find(|a| a.id == self.asset) else {
            return Ok(());
        };
        let origin = asset.media.start_us.unwrap_or(0);
        let frame = |us: i64| wave::to_frame(us.saturating_sub(origin).max(0) as u64);
        let Some((from, to)) = self
            .prior
            .iter()
            .chain(&self.next.words)
            .map(|w| (frame(w.start_us), frame(w.end_us)))
            .reduce(|(a, b), (x, y)| (a.min(x), b.max(y)))
        else {
            return Ok(());
        };
        let active = clip.source_id == self.asset
            && clip.stream.unwrap_or(asset.media.primary_stream_index) == self.stream;
        if from >= to || (active && (from < clip.source_start_frame || to > clip.source_end_frame))
        {
            return Ok(());
        }
        let mut windows = SourceWindows::new();
        if active {
            windows.insert(
                (seq.root(clip).into(), clip.source_id.clone(), clip.stream),
                vec![Range {
                    start: from,
                    end: to,
                }],
            );
        }
        let project = |doc: TrackDocument| {
            let docs = Arc::new(doc);
            manuscript_projection::project(
                &seq,
                &after.assets,
                &after.draft.primary_streams,
                Some(&windows),
                |_, _| Ok(Arc::clone(&docs)),
            )
        };
        let previous = project(TrackDocument {
            words: self.prior,
            emotions: vec![],
            marks: vec![],
            outline: vec![],
            structure: vec![],
        })?;
        let next = project(self.next)?;
        let (undo, redo) = history::availability(tx, true)?;
        // Keep remove/words in the existing projection format for old consumers.
        // A save on another stream still advances the watermark, with no words.
        let payload = json!({
            "baseChange": after.change - 1, "change": after.change,
            "revision": after.revision, "audioRevision":after.audio_revision(),
            "timeline": TimelineView::new(after, &seq, None), "editTraces": seq.projected_edit_traces(),
            "canUndo": after.can_undo, "canRedo": after.can_redo, "desktopCanUndo": undo, "desktopCanRedo": redo,
            "remove":previous.words.iter().map(|word| &word.id).collect::<Vec<_>>(),
            "words":next.words, "marks":next.marks,
            "speech":{"assetId":self.asset, "stream":self.stream, "clipId":active.then_some(&clip.id),
                      "fromFrame":from,"toFrame":to}
        });
        manuscript_changes::initialize(tx)?;
        manuscript_changes::append(tx, after, payload)
    }
}
