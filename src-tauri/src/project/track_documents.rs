use super::{
    error::{Error, Result},
    model::{Mark, Snapshot, validate_content_mark},
    store::{Store, check_revision},
};
use crate::{
    media::{self, AlignmentStatus, Asset, StructureEntry, StructureKind, TrackDocument},
    timeline, wave,
};
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

pub(super) const TRACK_DOCUMENTS: &str = "CREATE TABLE IF NOT EXISTS track_documents (
    asset_id TEXT NOT NULL, stream INTEGER NOT NULL, data TEXT NOT NULL,
    PRIMARY KEY (asset_id, stream)
);";

impl Store {
    pub fn track_document(&self, id: &str, stream: usize) -> Result<TrackDocument> {
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let state = Self::read(&transaction)?;
        Self::aligned_track_document(&transaction, &state.current, id, stream)
    }

    pub fn track_page(
        &self,
        id: &str,
        stream: usize,
        offset: usize,
        max_chars: usize,
        revision: Option<u64>,
    ) -> Result<serde_json::Value> {
        if max_chars == 0 {
            return Err(Error::new("INVALID_ARGUMENT", "每页至少需要一个字符。"));
        }
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction()?;
        let state = Self::read(&transaction)?;
        if let Some(revision) = revision {
            check_revision(&state.current, revision)?;
        }
        let document = Self::aligned_track_document(&transaction, &state.current, id, stream)?;
        let start = offset.min(document.words.len());
        let mut end = start;
        let mut actual_chars = 0;
        while let Some(word) = document.words.get(end) {
            let count = word.text.chars().count();
            if end > start && count > max_chars.saturating_sub(actual_chars) {
                break;
            }
            actual_chars += count;
            end += 1;
        }
        let words = &document.words[start..end];
        let ids: HashSet<_> = words.iter().map(|word| word.id.as_str()).collect();
        let marks: Vec<_> = document
            .marks
            .iter()
            .filter(|mark| mark.anchor.ids.iter().any(|id| ids.contains(id.as_str())))
            .collect();
        let structure: Vec<_> = document
            .structure
            .iter()
            .filter(|entry| ids.contains(entry.word_id.as_str()))
            .collect();
        Ok(
            serde_json::json!({"assetId": id, "streamIndex": stream, "revision": state.current.revision,
            "words": words, "marks": marks, "structure": structure, "charCount": actual_chars,
            "nextOffset": (end < document.words.len()).then_some(end)}),
        )
    }

    pub fn add_track_mark(
        &self,
        id: &str,
        stream: usize,
        revision: u64,
        mut mark: Mark,
    ) -> Result<TrackDocument> {
        validate_content_mark(&mark)?;
        self.write_transaction(|state, transaction| {
            check_revision(&state.current, revision)?;
            let mut document =
                Self::aligned_track_document(transaction, &state.current, id, stream)?;
            let ids: HashSet<_> = document.words.iter().map(|word| word.id.as_str()).collect();
            if mark
                .anchor
                .ids
                .iter()
                .any(|word| !ids.contains(word.as_str()))
            {
                return Err(Error::new("INVALID_MARK", "标记范围必须属于当前音轨文稿。"));
            }
            mark.id = ((state.current.change + 1)..)
                .map(|serial| format!("track-mark-{serial}"))
                .find(|id| document.marks.iter().all(|existing| existing.id != *id))
                .unwrap();
            document.marks.push(mark);
            document.structure.clear();
            transaction.execute(
                "UPDATE track_documents SET data = ?1 WHERE asset_id = ?2 AND stream = ?3",
                params![serde_json::to_string(&document)?, id, stream as i64],
            )?;
            Ok(true)
        })?;
        self.track_document(id, stream)
    }

    pub fn set_track_structure(
        &self,
        id: &str,
        stream: usize,
        revision: u64,
        entry: StructureEntry,
    ) -> Result<TrackDocument> {
        self.write_transaction(|state, transaction| {
            check_revision(&state.current, revision)?;
            let document = Self::aligned_track_document(transaction, &state.current, id, stream)?;
            let invalid = |message| Error::new("INVALID_STRUCTURE", message);
            let positions: BTreeMap<_, _> = document
                .words
                .iter()
                .enumerate()
                .map(|(index, word)| (word.id.as_str(), index))
                .collect();
            if !positions.contains_key(entry.word_id.as_str()) {
                return Err(invalid("请选择当前音轨文稿中的有效位置。"));
            }
            let asset = timeline::find_asset(&state.current.assets, id)?;
            let sequence = state.current.draft.asset_sequence(asset, false)?;
            let position = |node: &StructureEntry| {
                positions
                    .get(node.word_id.as_str())
                    .map(|&index| {
                        let word = &document.words[index];
                        sequence
                            .project_word(asset, stream, word)
                            .first()
                            .map(|hit| hit.start_frame)
                            .unwrap_or_else(|| {
                                wave::to_frame(
                                    word.start_us
                                        .saturating_sub(asset.media.start_us.unwrap_or(0))
                                        .max(0) as u64,
                                )
                            })
                    })
                    .unwrap_or(u64::MAX)
            };
            let mut entries = document.structure;
            let old = entries.clone();
            entries.retain(|node| node.word_id != entry.word_id);
            if entry.kind != StructureKind::Remove {
                entries.push(entry);
            }
            entries.sort_by_cached_key(position);
            let mut previous = 0;
            for node in &entries {
                if let StructureKind::Heading { level, title } = &node.kind {
                    if !(1..=3).contains(level) || *level > previous + 1 || title.trim().is_empty()
                    {
                        return Err(invalid("请输入标题，并按一级、二级、三级的顺序建立层级。"));
                    }
                    previous = *level;
                }
            }
            if entries == old {
                return Ok(false);
            }
            let mut next = state.current.draft.clone();
            next.track_structure
                .entry(id.to_owned())
                .or_default()
                .insert(stream, entries);
            state.apply(next);
            Ok(true)
        })?;
        self.track_document(id, stream)
    }

    pub(super) fn aligned_track_document(
        connection: &Connection,
        snapshot: &Snapshot,
        id: &str,
        stream: usize,
    ) -> Result<TrackDocument> {
        let asset = snapshot
            .assets
            .iter()
            .find(|asset| asset.id == id)
            .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))?;
        asset.track(stream)?;
        if !asset.aligned_streams.contains(&stream) {
            return Err(Error::new(
                "ALIGNMENT_NOT_READY",
                "该轨还没有可用的对齐文稿。",
            ));
        }
        let mut document = Self::read_track_document(connection, id, stream)?;
        if let Some(entries) = snapshot
            .draft
            .track_structure
            .get(id)
            .and_then(|streams| streams.get(&stream))
        {
            document.structure.clone_from(entries);
        }
        Ok(document)
    }

    pub(super) fn read_track_document(
        connection: &Connection,
        id: &str,
        stream: usize,
    ) -> Result<TrackDocument> {
        let json: String = connection.query_row(
            "SELECT data FROM track_documents WHERE asset_id = ?1 AND stream = ?2",
            params![id, stream as i64],
            |row| row.get(0),
        )?;
        let mut document: TrackDocument = serde_json::from_str(&json)?;
        // Legacy refinements have an untimed base and only single-character siblings.
        // A corrected range can retain a former character ID while it waits for new timings.
        fn base_id(id: &str) -> Option<&str> {
            let (base, index) = id.rsplit_once(":speech:")?;
            index
                .parse::<usize>()
                .ok()
                .filter(|&index| index > 0)
                .map(|_| base)
        }
        if !document
            .words
            .iter()
            .any(|word| !word.character_timed && base_id(&word.id).is_some())
        {
            return Ok(document);
        }
        let mut possible = std::collections::HashSet::new();
        let mut incompatible = std::collections::HashSet::new();
        let mut bases = std::collections::HashSet::new();
        for word in &document.words {
            let base = base_id(&word.id).unwrap_or(&word.id);
            if base == word.id {
                bases.insert(base);
            }
            let mut spoken = word.text.chars().filter(|ch| ch.is_alphanumeric());
            let single_han = matches!(
                spoken.next(),
                Some('\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{2ffff}')
            ) && spoken.next().is_none();
            if word.character_timed || !single_han {
                incompatible.insert(base);
            } else if base != word.id {
                possible.insert(base);
            }
        }
        let refined: std::collections::HashSet<String> = possible
            .difference(&incompatible)
            .filter(|base| bases.contains(**base))
            .map(|base| (*base).to_owned())
            .collect();
        for word in &mut document.words {
            if refined.contains(base_id(&word.id).unwrap_or(&word.id)) {
                word.character_timed = true;
            }
        }
        Ok(document)
    }

    pub fn put_track_document(
        &self,
        id: &str,
        stream: usize,
        document: TrackDocument,
    ) -> Result<Asset> {
        self.save_track_document(id, stream, document, false)
    }

    pub fn import_track_srt(&self, id: &str, stream: usize, input: &Path) -> Result<Asset> {
        let asset = self.asset(id)?;
        let origin = asset
            .track(stream)?
            .start_us
            .or(asset.media.start_us)
            .unwrap_or(0);
        let document = media::read_track_srt(input, origin)?;
        self.save_track_document(id, stream, document, true)
    }

    fn save_track_document(
        &self,
        id: &str,
        stream: usize,
        mut document: TrackDocument,
        attach_only: bool,
    ) -> Result<Asset> {
        let snapshot = self.write_transaction(|state, transaction| {
            let asset = state
                .current
                .assets
                .iter_mut()
                .find(|asset| asset.id == id)
                .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))?;
            if attach_only && asset.aligned_streams.contains(&stream) {
                let existing = Self::read_track_document(transaction, id, stream)?;
                if existing.words == document.words {
                    return Ok(false);
                }
                return Err(Error::new(
                    "SUBTITLES_ALREADY_ATTACHED",
                    "这条音轨已有文稿。现有字幕和标记已保留。",
                ));
            }
            if !attach_only {
                document.emotions.clear();
                if asset.aligned_streams.contains(&stream) {
                    let mut existing = Self::read_track_document(transaction, id, stream)?;
                    document.emotions = std::mem::take(&mut existing.emotions);
                    state.speech =
                        super::speech_delta::replacement(id, stream, &existing, &document);
                }
            }
            asset.validate_document(stream, &document)?;
            let json = serde_json::to_string(&document)?;
            transaction.execute_batch(TRACK_DOCUMENTS)?;
            let changes = transaction.execute(
                "INSERT INTO track_documents VALUES (?1, ?2, ?3)
                 ON CONFLICT(asset_id, stream) DO UPDATE SET data = excluded.data
                 WHERE track_documents.data != excluded.data",
                params![id, stream as i64, json],
            )?;
            if changes == 0 {
                return Ok(false);
            }
            if attach_only {
                super::speech_jobs::supersede_transcription(transaction, id, stream)?;
            }
            if !asset.aligned_streams.contains(&stream) {
                asset.aligned_streams.push(stream);
                asset.aligned_streams.sort_unstable();
            }
            asset.alignment_status = if asset.aligned_streams.len() == asset.media.tracks.len() {
                AlignmentStatus::Ready
            } else {
                AlignmentStatus::Partial
            };
            state.current.revision += 1;
            Ok(true)
        })?;
        snapshot
            .assets
            .into_iter()
            .find(|asset| asset.id == id)
            .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))
    }
}
