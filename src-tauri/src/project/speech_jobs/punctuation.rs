use super::*;
const PUNCTUATION_BATCH_US: u64 = 16_000_000;
use crate::speech::punctuation::insertions;

pub(super) const CUES: &str = "{}";

fn enqueue(
    db: &Connection,
    asset: &Asset,
    stream: usize,
    source: &str,
    batch: Range<u64>,
) -> Result<()> {
    db.execute(
        "INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues)
         VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT DO NOTHING",
        params![
            asset.id,
            stream as i64,
            batch.start as i64,
            batch.end as i64,
            source,
            CUES
        ],
    )?;
    Ok(())
}

fn bucket(start: i64, origin: i64) -> u64 {
    (start.saturating_sub(origin).max(0) as u64 / PUNCTUATION_BATCH_US) * PUNCTUATION_BATCH_US
}

// A model sees an artificial end of input when the last timed character
// straddles two buckets. Keep that boundary and any already punctuated cue intact.
fn bucket_replacement(word: &Word, proposed: String, end: i64) -> String {
    if word.end_us > end
        && (word.character_timed
            || word
                .text
                .trim_end()
                .ends_with(crate::speech::punctuation::is_mark))
    {
        return word.text.clone();
    }
    proposed
}

fn queue_words(
    db: &Connection,
    asset: &Asset,
    stream: usize,
    source: &str,
    words: &[Word],
) -> Result<()> {
    let origin = asset.media.start_us.unwrap_or(0);
    let mut previous = None;
    for word in words {
        let start = bucket(word.start_us, origin);
        if previous != Some(start) {
            enqueue(
                db,
                asset,
                stream,
                source,
                start..start + PUNCTUATION_BATCH_US,
            )?;
            previous = Some(start);
        }
    }
    Ok(())
}

pub(super) struct Draft {
    pub(super) words: Vec<Word>,
    replacements: Option<Vec<String>>,
    candidate: Option<String>,
}

// A model can see exactly the same text before and after character timing.
// Only accept an unchanged word or the complete ordered expansion of that
// same ASR cue. A moved edge, edit, omitted letter or different id means retry.
fn same_membership(before: &[Word], after: &[Word]) -> bool {
    let mut rest = after;
    for old in before {
        if rest.first() == Some(old) {
            rest = &rest[1..];
            continue;
        }
        if old.character_timed || !old.id.starts_with("speech:") || units(&old.text).is_none() {
            return false;
        }
        for (i, text) in pieces(&old.text).iter().enumerate() {
            let Some((unit, tail)) = rest.split_first() else {
                return false;
            };
            let id = if i == 0 {
                old.id.clone()
            } else {
                format!("{}:speech:{i}", old.id)
            };
            if !unit.character_timed || unit.id != id || unit.text != *text {
                return false;
            }
            rest = tail;
        }
    }
    rest.is_empty()
}
impl Store {
    pub fn speech_punctuate(&self, id: &str, stream: usize) -> Result<()> {
        if Profiles::load()?.punctuate.is_none() {
            return Err(Error::new(
                "SPEECH_PUNCTUATION_UNSUPPORTED",
                "本地未配置标点模型。",
            ));
        }
        self.queue_punctuation(id, stream, true)
    }

    pub(super) fn queue_punctuation(&self, id: &str, stream: usize, manual: bool) -> Result<()> {
        let mut db = self.connect(false)?;
        initialize(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let state = Self::read(&tx)?;
        let asset = crate::timeline::find_asset(&state.current.assets, id)?;
        asset.track(stream)?;
        let source = source_key(asset)?;
        if manual {
            tx.execute("UPDATE speech_chunks SET status='queued',error=NULL WHERE asset=?1 AND stream=?2 AND source=?3 AND cues=?4 AND status='failed'",
                params![id,stream as i64,source,CUES])?;
        } else if !asset.aligned_streams.contains(&stream) || !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM speech_chunks WHERE asset=?1 AND stream=?2 AND source=?3 AND cues='[]' AND status IN ('done','review'))",
            params![id,stream as i64,source], |r| r.get::<_,bool>(0))? {
            return Ok(());
        }
        let doc = Self::read_track_document(&tx, id, stream)?;
        queue_words(&tx, asset, stream, &source, &doc.words)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn queue_asr_punctuation(
        tx: &Connection,
        asset: &Asset,
        chunk: &Chunk,
        published: &[Word],
    ) -> Result<()> {
        queue_words(tx, asset, chunk.stream, &chunk.source, published)?;
        // A later ASR window can add text to an already processed bucket.
        for word in published {
            let start = bucket(word.start_us, asset.media.start_us.unwrap_or(0));
            tx.execute("UPDATE speech_chunks SET status='queued',error=NULL
                WHERE asset=?1 AND stream=?2 AND start_us=?3 AND source=?4 AND cues=?5 AND status='done'",
                params![asset.id, chunk.stream as i64, start as i64, chunk.source, CUES])?;
        }
        Ok(())
    }

    pub(super) fn punctuate_chunk(
        &self,
        db: &Connection,
        chunk: &Chunk,
        profiles: &Profiles,
        worker: &mut Option<Worker>,
        emit: &dyn Fn(SpeechEvent),
    ) -> Result<()> {
        let draft = self.predict_punctuation(db, chunk, profiles, worker, || false, true)?;
        self.apply_punctuation(
            db,
            chunk,
            &profiles.punctuate.as_ref().unwrap().model,
            draft,
            emit,
        )?;
        Ok(())
    }
    pub(super) fn predict_punctuation(
        &self,
        db: &Connection,
        chunk: &Chunk,
        profiles: &Profiles,
        worker: &mut Option<Worker>,
        stop: impl Fn() -> bool,
        bootstrap_pcm: bool,
    ) -> Result<Draft> {
        let profile = profiles
            .punctuate
            .as_ref()
            .ok_or_else(|| Error::new("SPEECH_PUNCTUATION_UNSUPPORTED", "本地未配置标点模型。"))?;
        let asset = self.asset(&chunk.asset)?;
        if source_key(&asset)? != chunk.source {
            return Err(Error::new(
                "SPEECH_STALE_SOURCE",
                "源素材已改变，请重新登记。",
            ));
        }
        let cancelled = || {
            stop()
                || db
                    .query_row(
                        "SELECT status!='running' FROM speech_chunks WHERE id=?1",
                        [chunk.id],
                        |row| row.get::<_, bool>(0),
                    )
                    .unwrap_or(true)
        };
        let origin = asset.media.start_us.unwrap_or(0);
        let boundary = |position: u64| origin.saturating_add(position as i64);
        let range = |words: &[Word]| {
            words.partition_point(|w| w.start_us < boundary(chunk.start))
                ..words.partition_point(|w| w.start_us < boundary(chunk.end))
        };
        let original = Self::read_track_document(db, &chunk.asset, chunk.stream)?;
        let words = &original.words[range(&original.words)];
        crate::perf::timeline::owners(words);
        let mut replacements = None;
        let mut proposed = None;
        if !words.is_empty() {
            let pieces: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
            // ASR deliberately protects time-to-first-text. Use the cold
            // punctuation call after that text instead, for a single known
            // upcoming detector window. Punctuation itself remains text-only.
            let bootstrap =
                bootstrap_pcm && worker.is_none() && asset.aligned_streams.contains(&chunk.stream);
            let mut punctuate =
                || instance(worker, profile)?.punctuate(&pieces.concat(), cancelled);
            let candidate = if bootstrap {
                read_ahead::overlap(
                    &self.0,
                    &crate::pcm_cache::directory(&self.0),
                    &asset,
                    chunk,
                    profiles.transcribe.input_limit_us(),
                    punctuate,
                )
            } else {
                punctuate()
            }?;
            replacements = Some(insertions(&pieces, &candidate).ok_or_else(|| {
                Error::new(
                    "SPEECH_PUNCTUATION_TEXT_CHANGED",
                    "标点模型改动了原字，已保留原文。",
                )
            })?);
            proposed = Some(candidate);
        }
        Ok(Draft {
            words: words.to_vec(),
            replacements,
            candidate: proposed,
        })
    }
    pub(super) fn apply_punctuation(
        &self,
        _db: &Connection,
        chunk: &Chunk,
        model: &str,
        draft: Draft,
        emit: &dyn Fn(SpeechEvent),
    ) -> Result<Vec<(Word, Word)>> {
        let Draft {
            words,
            mut replacements,
            candidate,
        } = draft;
        let mut rebased = false;
        let mut updated = Vec::new();
        let mut stale = false;
        let mut changed = false;
        let snapshot = self.write_transaction(|state, tx| {
            let running = tx.query_row(
                "SELECT status='running' FROM speech_chunks WHERE id=?1",
                [chunk.id],
                |row| row.get::<_, bool>(0),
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
            let mut document = Self::read_track_document(tx, &chunk.asset, chunk.stream)?;
            let origin = asset.media.start_us.unwrap_or(0);
            let boundary = |position: u64| origin.saturating_add(position as i64);
            let current_range = document
                .words
                .partition_point(|w| w.start_us < boundary(chunk.start))
                ..document
                    .words
                    .partition_point(|w| w.start_us < boundary(chunk.end));
            let prior = super::super::speech_delta::capture(
                &document,
                document.words[current_range.clone()]
                    .iter()
                    .map(|w| (w.start_us, w.end_us)),
            );
            let current = &mut document.words[current_range];
            if current != words.as_slice()
                && same_membership(&words, current)
                && let Some(candidate) = candidate
                && let Some(fresh) = insertions(
                    &current.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(),
                    &candidate,
                )
            {
                replacements = Some(fresh);
                rebased = true;
            }
            if !rebased && current != words.as_slice() {
                stale = true;
                tx.execute(
                    "UPDATE speech_chunks SET status='queued' WHERE id=?1",
                    [chunk.id],
                )?;
                return Ok(false);
            }
            if let Some(replacements) = replacements {
                for (word, text) in current.iter_mut().zip(replacements) {
                    let text = bucket_replacement(word, text, boundary(chunk.end));
                    if word.text != text {
                        let before = word.clone();
                        word.text = text;
                        updated.push((before, word.clone()));
                        changed = true;
                    }
                }
            }
            if changed {
                state.speech = prior.and_then(|p| p.finish(&chunk.asset, chunk.stream, &document));
                tx.execute(
                    "UPDATE track_documents SET data=?3 WHERE asset_id=?1 AND stream=?2",
                    params![
                        chunk.asset,
                        chunk.stream as i64,
                        serde_json::to_string(&document)?
                    ],
                )?;
            }
            tx.execute(
                "UPDATE speech_chunks SET status='done',error=NULL,model=?2 WHERE id=?1",
                params![chunk.id, model],
            )?;
            Ok(changed)
        })?;
        crate::perf::timeline::marker(if stale {
            "retry_membership"
        } else if rebased {
            "rebase_membership"
        } else {
            "punctuate"
        });
        if changed {
            emit(SpeechEvent::TranscriptSaved {
                change: snapshot.change,
                revision: snapshot.revision,
            });
        }
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punctuation_does_not_break_a_corrected_sentence_at_the_bucket_edge() {
        let mut word = Word {
            id: "cue".into(),
            text: "聊".into(),
            start_us: 47_990_000,
            end_us: 48_110_000,
            character_timed: true,
        };
        assert_eq!(bucket_replacement(&word, "聊。".into(), 48_000_000), "聊");
        word.character_timed = false;
        word.text = "聊着你就知道哎。".into();
        assert_eq!(
            bucket_replacement(&word, "聊着，你就知道哎。".into(), 48_000_000),
            word.text
        );
        word.text = "还需补标点".into();
        assert_eq!(
            bucket_replacement(&word, "还需补标点。".into(), 48_000_000),
            "还需补标点。"
        );
    }
}
#[cfg(test)]
mod membership_tests {
    use super::*;
    #[test]
    fn only_identical_bucket_can_reuse_punctuation_after_fa() {
        let old = Word {
            id: "speech:4:0".into(),
            text: "清晨".into(),
            character_timed: false,
            start_us: 0,
            end_us: 200,
        };
        let first = Word {
            text: "清".into(),
            end_us: 100,
            character_timed: true,
            ..old.clone()
        };
        let second = Word {
            id: "speech:4:0:speech:1".into(),
            text: "晨".into(),
            start_us: 100,
            character_timed: true,
            ..old.clone()
        };
        let previous = std::slice::from_ref(&old);
        assert!(same_membership(previous, &[first.clone(), second.clone()]));
        assert!(!same_membership(previous, std::slice::from_ref(&first)));
        assert!(!same_membership(
            previous,
            &[
                first.clone(),
                Word {
                    text: "晨。".into(),
                    ..second.clone()
                }
            ]
        ));
        assert!(!same_membership(
            previous,
            &[
                first,
                Word {
                    id: "speech:9:1".into(),
                    ..second
                }
            ]
        ));
    }
}
