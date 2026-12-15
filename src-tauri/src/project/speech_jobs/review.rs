use super::{Chunk, Cues, Error, Result, Store, Word, source_key};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRequest {
    chunk_id: i64,
    cue_id: Option<String>,
    decision: ReviewDecision,
    revision: Option<u64>,
    text: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReviewDecision {
    Keep,
    Accept,
    Correct,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDetail {
    revision: u64,
    current: Option<String>,
    candidate: Option<String>,
    start_us: i64,
    end_us: i64,
    can_change: bool,
}

struct ReviewSource {
    chunk: Chunk,
    candidate: Option<Word>,
    affected: std::ops::Range<usize>,
    doc: crate::media::TrackDocument,
    origin: i64,
    has_anchors: bool,
    punctuation: bool,
    transcription: bool,
    has_cue: bool,
}

pub(super) fn review_range(
    words: &[Word],
    bounds: std::ops::Range<i64>,
    punctuation: bool,
) -> std::ops::Range<usize> {
    let first = words.partition_point(|word| {
        if punctuation {
            word.start_us < bounds.start
        } else {
            word.end_us <= bounds.start
        }
    });
    let last = words.partition_point(|word| word.start_us < bounds.end);
    first..last
}

pub(super) fn review_text(words: &[Word]) -> Option<String> {
    (!words.is_empty()).then(|| words.iter().map(|word| word.text.as_str()).collect())
}

fn load(
    db: &Connection,
    state: &super::super::store::State,
    chunk_id: i64,
    cue_id: Option<&str>,
) -> Result<ReviewSource> {
    let stale = || {
        Error::new(
            "SPEECH_STALE_REVIEW",
            "这条已经处理或文稿已更新，请重新打开核对。",
        )
    };
    let (asset, stream, start, end, source, cues): (String, usize, u64, u64, String, String) = db
        .query_row(
            &format!("SELECT asset,stream,start_us,end_us,source,cues FROM speech_chunks c WHERE id=?1 AND status IN ('review','failed') AND NOT ({})", super::ASR_BLOCKED),
            [chunk_id],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize, r.get::<_, i64>(2)? as u64,
                r.get::<_, i64>(3)? as u64, r.get(4)?, r.get(5)?)),
        ).optional()?.ok_or_else(stale)?;
    let media = crate::timeline::find_asset(&state.current.assets, &asset)?;
    if source_key(media)? != source {
        return Err(stale());
    }
    let origin = media.media.start_us.unwrap_or(0);
    let doc = if media.aligned_streams.contains(&stream) {
        Store::read_track_document(db, &asset, stream)?
    } else {
        crate::media::TrackDocument {
            words: vec![],
            emotions: vec![],
            marks: vec![],
            outline: vec![],
            structure: vec![],
        }
    };
    let mut candidate = None;
    let bounds = if let Some(cue_id) = cue_id {
        if cues == "[]" {
            let json: String = db
                .query_row(
                    "SELECT candidate FROM speech_asr_conflicts WHERE chunk=?1 AND cue=?2",
                    params![chunk_id, cue_id],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(stale)?;
            let word: Word = serde_json::from_str(&json)?;
            let bounds = word.start_us..word.end_us;
            candidate = Some(word);
            bounds
        } else {
            db.query_row(
                "SELECT 1 FROM speech_cue_failures WHERE chunk=?1 AND cue=?2",
                params![chunk_id, cue_id],
                |_| Ok(()),
            )
            .optional()?
            .ok_or_else(stale)?;
            let index = doc
                .words
                .iter()
                .position(|word| word.id == cue_id && !word.character_timed)
                .ok_or_else(stale)?;
            let word = &doc.words[index];
            word.start_us..word.end_us
        }
    } else {
        let has_targets: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM speech_asr_conflicts WHERE chunk=?1 UNION ALL SELECT 1 FROM speech_cue_failures WHERE chunk=?1)",
            [chunk_id], |r| r.get(0),
        )?;
        if has_targets {
            return Err(stale());
        }
        (origin + start as i64)..(origin + end as i64)
    };
    let punctuation = cues == super::punctuation::CUES;
    let affected = review_range(&doc.words, bounds, punctuation);
    let (first, last) = (affected.start, affected.end);
    let anchor_start = if candidate
        .as_ref()
        .is_some_and(|word| first < last && word.start_us < doc.words[first].start_us)
    {
        first
    } else {
        (first + 1).min(last)
    };
    let retired = &doc.words[anchor_start..last];
    let retired_id = |id: &str| retired.iter().any(|word| word.id == id);
    let has_anchors =
        doc.marks
            .iter()
            .any(|mark| mark.anchor.ids.iter().any(|id| retired_id(id)))
            || doc.outline.iter().any(|outline| {
                retired_id(&outline.first_word_id) || retired_id(&outline.last_word_id)
            })
            || state
                .current
                .draft
                .source_sequences
                .get(&asset)
                .into_iter()
                .chain(state.current.draft.main_sequence.iter())
                .any(|sequence| {
                    sequence
                        .clips
                        .iter()
                        .filter(|clip| clip.source_id == asset)
                        .any(|clip| {
                            retired.iter().any(|word| {
                                sequence
                                    .structure
                                    .contains_key(&sequence.structure_key(clip, &word.id))
                            })
                        })
                });
    Ok(ReviewSource {
        chunk: Chunk {
            id: chunk_id,
            asset,
            stream,
            start,
            end,
            source,
            cues: Cues(vec![]),
        },
        candidate,
        affected,
        doc,
        origin,
        has_anchors,
        punctuation,
        transcription: cues == "[]",
        has_cue: cue_id.is_some(),
    })
}

impl ReviewSource {
    fn detail(&self, revision: u64) -> ReviewDetail {
        let words = &self.doc.words[self.affected.clone()];
        let start = self
            .candidate
            .as_ref()
            .map_or(self.origin + self.chunk.start as i64, |word| word.start_us);
        let end = self
            .candidate
            .as_ref()
            .map_or(self.origin + self.chunk.end as i64, |word| word.end_us);
        ReviewDetail {
            revision,
            current: review_text(words),
            candidate: self.candidate.as_ref().map(|word| word.text.clone()),
            start_us: words.first().map_or(start, |word| {
                if self.candidate.is_some() {
                    word.start_us.min(start)
                } else {
                    word.start_us
                }
            }) - self.origin,
            end_us: words.last().map_or(end, |word| {
                if self.candidate.is_some() {
                    word.end_us.max(end)
                } else {
                    word.end_us
                }
            }) - self.origin,
            can_change: (self.transcription && words.is_empty())
                || (!words.is_empty() && (self.punctuation || self.has_cue && !self.has_anchors)),
        }
    }
}

impl Store {
    pub fn speech_review_detail(
        &self,
        chunk_id: i64,
        cue_id: Option<&str>,
    ) -> Result<ReviewDetail> {
        let mut db = self.connect(false)?;
        super::initialize(&db)?;
        let tx = db.transaction()?;
        let state = Self::read(&tx)?;
        Ok(load(&tx, &state, chunk_id, cue_id)?.detail(state.current.revision))
    }

    pub fn speech_resolve_review(&self, request: ReviewRequest) -> Result<()> {
        super::initialize(&self.connect(false)?)?;
        self.write_transaction(|state, tx| {
            let mut source = load(tx, state, request.chunk_id, request.cue_id.as_deref())?;
            let detail = source.detail(state.current.revision);
            let replacement = match request.decision {
                ReviewDecision::Keep => None,
                ReviewDecision::Accept => Some(detail.candidate.as_deref().unwrap_or_default()),
                ReviewDecision::Correct => request.text.as_deref(),
            };
            if source.transcription && detail.current.is_none() && matches!(request.decision, ReviewDecision::Keep) {
                return Err(Error::new("INVALID_CORRECTION", "这段还没有正文。请补写文字，或稍后处理。"));
            }
            let mut changed = false;
            if !matches!(request.decision, ReviewDecision::Keep) {
                if request.revision != Some(detail.revision) {
                    return Err(Error::new(
                        "VERSION_CONFLICT",
                        "文稿已经更新，请重新读取这条核对。",
                    ));
                }
                let text = replacement
                    .filter(|text| !text.trim().is_empty())
                    .ok_or_else(|| {
                        Error::new("INVALID_CORRECTION", "请提供非空的校正文字或可用的候选。")
                    })?;
                if !detail.can_change {
                    return Err(Error::new(
                        "SPEECH_REVIEW_ANCHOR",
                        "这个区间没有可校正的正文，或跨越已有标记和大纲。请在正文中分别检查。",
                    ));
                }
                let words = &source.doc.words[source.affected.clone()];
                if source.punctuation {
                    let pieces = words
                        .iter()
                        .map(|word| word.text.as_str())
                        .collect::<Vec<_>>();
                    let adjusted = crate::speech::punctuation::insertions(&pieces, text)
                        .ok_or_else(|| {
                            Error::new(
                                "INVALID_CORRECTION",
                                "补标点核对只接受标点修改，保留原字和已有字级时间。",
                            )
                        })?;
                    for (word, text) in source.doc.words[source.affected.clone()]
                        .iter_mut()
                        .zip(adjusted)
                    {
                        changed |= word.text != text;
                        word.text = text;
                    }
                } else if detail.current.as_deref() != Some(text) {
                    let mut corrected = words.first().cloned().unwrap_or_else(|| Word {
                        id: format!("speech:{}:review", source.chunk.id),
                        text: String::new(),
                        start_us: source.origin + detail.start_us,
                        end_us: source.origin + detail.end_us,
                        character_timed: false,
                    });
                    corrected.text = text.into();
                    corrected.character_timed = false;
                    if source.candidate.is_some() {
                        corrected.start_us = source.origin + detail.start_us;
                        corrected.end_us = source.origin + detail.end_us;
                    }
                    let asset =
                        crate::timeline::find_asset(&state.current.assets, &source.chunk.asset)?;
                    super::enqueue_corrected_cue(tx, asset, source.chunk.stream, &corrected)?;
                    source
                        .doc
                        .words
                        .splice(source.affected.clone(), [corrected]);
                    changed = true;
                }
                if changed {
                    Self::save_speech_document(state, tx, &source.chunk, &source.doc)?;
                }
            }
            let decision = match request.decision {
                ReviewDecision::Keep => "keep",
                ReviewDecision::Accept => "accept",
                ReviewDecision::Correct => "correct",
            };
            tx.execute(
                "INSERT INTO speech_review_decisions VALUES(?1,?2,?3)",
                params![
                    request.chunk_id,
                    request.cue_id.as_deref().unwrap_or_default(),
                    decision
                ],
            )?;
            if let Some(cue) = request.cue_id.as_deref() {
                tx.execute(
                    "DELETE FROM speech_asr_conflicts WHERE chunk=?1 AND cue=?2",
                    params![request.chunk_id, cue],
                )?;
                tx.execute(
                    "DELETE FROM speech_cue_failures WHERE chunk=?1 AND cue=?2",
                    params![request.chunk_id, cue],
                )?;
            }
            tx.execute(
                "UPDATE speech_chunks SET status='done',error=NULL WHERE id=?1
                 AND NOT EXISTS(SELECT 1 FROM speech_asr_conflicts WHERE chunk=?1)
                 AND NOT EXISTS(SELECT 1 FROM speech_cue_failures WHERE chunk=?1)",
                [request.chunk_id],
            )?;
            if source.transcription {
                let asset =
                    crate::timeline::find_asset(&state.current.assets, &source.chunk.asset)?;
                let from = source.origin + detail.start_us;
                let to = source.origin + detail.end_us;
                let words = &source.doc.words;
                let first = words.partition_point(|word| word.end_us <= from);
                let last = words.partition_point(|word| word.start_us < to);
                if let Some(words) = words.get(first..last) {
                    for cue in words.iter().filter(|word| !word.character_timed) {
                        super::enqueue_corrected_cue(tx, asset, source.chunk.stream, cue)?;
                    }
                    if super::Profiles::load().is_ok_and(|profiles| profiles.punctuate.is_some()) {
                        Self::queue_asr_punctuation(tx, asset, &source.chunk, words)?;
                        tx.execute("UPDATE speech_chunks SET status='queued',error=NULL
                            WHERE asset=?1 AND stream=?2 AND source=?3 AND cues=?4 AND status='failed'
                              AND start_us<?6 AND end_us>?5",
                            params![source.chunk.asset, source.chunk.stream as i64, source.chunk.source,
                                super::punctuation::CUES, detail.start_us, detail.end_us])?;
                    }
                }
            }
            Ok(changed)
        })?;
        Ok(())
    }
}

impl Store {
    pub fn speech_review_audio(
        &self,
        id: &str,
        stream: usize,
        start_us: u64,
        end_us: u64,
    ) -> Result<Vec<u8>> {
        if end_us <= start_us || end_us - start_us > super::JOINT_ALIGNMENT_MAX_US as u64 {
            return Err(Error::new(
                "INVALID_PREVIEW_RANGE",
                "请选择最多 30 秒的核对区间。",
            ));
        }
        let asset = self.asset(id)?;
        let cache = crate::pcm_cache::directory(&self.0);
        let _windows = super::pcm_windows::scope();
        let audio = super::speech_audio(&cache, &asset, stream, start_us..end_us, || false)?;
        std::fs::read(audio.path()).map_err(|error| Error::new("MEDIA_IO", error.to_string()))
    }
}
