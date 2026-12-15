//! Conservative re-transcription of stored ASR seam conflicts.
use super::{
    Chunk, Cues, Profiles, Request, Result, SpeechEvent, Store, Word, Worker, instance, seams,
    source_key, speech_audio, unix_ms,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{ops::Range, path::Path};

struct Conflict {
    chunk: i64,
    cue: String,
    data: String,
    asset: String,
    stream: usize,
    source: String,
}

#[derive(PartialEq)]
struct Published {
    left: String,
    single_asr_char: bool,
    text: String,
    range: Range<i64>,
}

fn published(document: &crate::media::TrackDocument, target: &Word) -> Option<Published> {
    let first = document
        .words
        .partition_point(|word| word.end_us <= target.start_us);
    let last = document
        .words
        .partition_point(|word| word.start_us < target.end_us);
    let words = document.words.get(first..last)?;
    Some(Published {
        left: document.words[first.saturating_sub(3)..first]
            .iter()
            .map(|w| w.text.as_str())
            .collect(),
        single_asr_char: words.len() == 1
            && seams::spoken_text(&words[0].text).chars().count() == 1
            && words[0].id.starts_with("speech:")
            && !words[0].id.contains(":review"),
        text: words.iter().map(|word| word.text.as_str()).collect(),
        range: words.first()?.start_us..words.last()?.end_us,
    })
}

pub(super) fn pending(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM speech_asr_conflicts f JOIN speech_chunks c ON c.id=f.chunk WHERE c.status='review')",
        [], |row| row.get(0),
    )?)
}

fn check_version(model: &str) -> String {
    format!("{model} / seam-repair-4")
}

// At the apparent end of a round check one consistent DB snapshot, including
// new jobs, paused tracks and seams that are deferred by playback pressure.
// None: quiescent, Some(true): only paused work, Some(false): keep running.
pub(super) fn backlog(db: &Connection, model: &str) -> Result<Option<bool>> {
    Ok(db.query_row(
        &format!("SELECT p.asset IS NOT NULL AND COALESCE(pr.priority,0)<>2 AS paused
         FROM speech_chunks c LEFT JOIN speech_pauses p USING(asset,stream)
         LEFT JOIN speech_priority pr ON pr.chunk=c.id
         WHERE c.status='queued' AND NOT ({})
         UNION ALL
         SELECT p.asset IS NOT NULL FROM speech_asr_conflicts f JOIN speech_chunks c ON c.id=f.chunk
         LEFT JOIN speech_seam_checks s ON s.chunk=f.chunk AND s.cue=f.cue AND s.candidate=f.candidate AND s.model=?1
         LEFT JOIN speech_pauses p USING(asset,stream)
         WHERE c.status='review' AND s.chunk IS NULL ORDER BY 1 LIMIT 1", super::ASR_BLOCKED),
        [check_version(model)], |row| row.get(0),
    ).optional()?)
}

impl Store {
    pub(super) fn check_next_seam(
        &self,
        db: &Connection,
        cache: &Path,
        profiles: &Profiles,
        asr: &mut Option<Worker>,
        emit: &dyn Fn(SpeechEvent),
        timing: &crate::speech::timing::Queue,
    ) -> Result<bool> {
        let profile = &profiles.transcribe;
        let check_version = check_version(&profile.model);
        let Some(conflict) = db.query_row(
            "SELECT c.id,f.cue,f.candidate,c.asset,c.stream,c.source
             FROM speech_asr_conflicts f JOIN speech_chunks c ON c.id=f.chunk
             LEFT JOIN speech_seam_checks s ON s.chunk=f.chunk AND s.cue=f.cue AND s.candidate=f.candidate AND s.model=?1
             LEFT JOIN speech_pauses p USING(asset,stream)
             WHERE c.status='review' AND s.chunk IS NULL AND p.asset IS NULL
               AND COALESCE((SELECT busy_until_ms FROM speech_playback_budget WHERE id=1),0)<=?2
             ORDER BY c.start_us,c.id,f.cue LIMIT 1",
            params![check_version, unix_ms()],
            |row| Ok(Conflict { chunk: row.get(0)?, cue: row.get(1)?, data: row.get(2)?, asset: row.get(3)?,
                stream: row.get::<_, i64>(4)? as usize, source: row.get(5)? }),
        ).optional()? else { return Ok(false) };
        timing.claim();
        let asset = self.asset(&conflict.asset)?;
        let candidate: Word = serde_json::from_str(&conflict.data)?;
        let document = Self::read_track_document(db, &conflict.asset, conflict.stream)?;
        let original = published(&document, &candidate);
        let mut corroborated = false;
        let mut missing = None;
        let mut joined = false;
        let mut interrupted = false;
        if let Some(original) = &original
            && source_key(&asset)? == conflict.source
        {
            let origin = asset.media.start_us.unwrap_or(0);
            let track = asset.track(conflict.stream)?;
            let track_start = track.start_us.unwrap_or(origin).max(origin);
            let media_end = asset
                .media
                .duration_us
                .map_or(i64::MAX, |duration| origin.saturating_add(duration));
            let track_end = track.duration_us.map_or(media_end, |duration| {
                track_start.saturating_add(duration).min(media_end)
            });
            let start = original
                .range
                .start
                .min(candidate.start_us)
                .saturating_sub(1_200_000)
                .max(track_start);
            let end = original
                .range
                .end
                .max(candidate.end_us)
                .saturating_add(1_200_000)
                .min(track_end);
            let cancel = || {
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM speech_playback_budget WHERE busy_until_ms>?1)
                    OR EXISTS(SELECT 1 FROM speech_pauses WHERE asset=?2 AND stream=?3)",
                    params![unix_ms(), conflict.asset, conflict.stream as i64],
                    |row| row.get(0),
                )
                .unwrap_or(true)
            };
            if end > start && end - start <= profile.input_limit_us() as i64 {
                let mut recognize = |window: Range<i64>| -> Result<Vec<Word>> {
                    let audio = speech_audio(
                        cache,
                        &asset,
                        conflict.stream,
                        (window.start - origin) as u64..(window.end - origin) as u64,
                        cancel,
                    )?;
                    let result = instance(asr, profile)?.recognize(
                        Request::Transcribe {
                            audio: audio.path(),
                            owned_start_ms: 0,
                            owned_end_ms: ((window.end - window.start) / 1000) as u64,
                        },
                        cancel,
                    )?;
                    Ok(result
                        .items
                        .into_iter()
                        .filter_map(|item| {
                            let start_us = window
                                .start
                                .saturating_add(item.start_ms.saturating_mul(1000));
                            let end_us = window
                                .start
                                .saturating_add(item.end_ms.saturating_mul(1000));
                            (start_us >= window.start
                                && end_us <= window.end
                                && start_us < end_us
                                && !item.text.trim().is_empty())
                            .then_some(Word {
                                id: String::new(),
                                text: item.text,
                                start_us,
                                end_us,
                                character_timed: false,
                            })
                        })
                        .collect())
                };
                let check = recognize(start..end);
                match check {
                    Ok(observed) => {
                        corroborated = observed.iter().any(|item| {
                            seams::corroborates_truncation(
                                (&original.text, original.range.clone()),
                                (&candidate.text, candidate.start_us..candidate.end_us),
                                (&item.text, item.start_us..item.end_us),
                            )
                        });
                        let single_edge =
                            original.single_asr_char && candidate.start_us >= original.range.start;
                        if !corroborated
                            && single_edge
                            && candidate.end_us - original.range.end >= 80_000
                            && original.range.end - original.range.start <= 600_000
                        {
                            for item in &observed {
                                if item.start_us > original.range.start + 180_000
                                    || item.end_us <= original.range.end
                                {
                                    continue;
                                }
                                if let Some(extra) = seams::continuation(
                                    &original.left,
                                    &original.text,
                                    &candidate.text,
                                    &item.text,
                                    item.end_us.abs_diff(candidate.end_us),
                                ) && (item.start_us.abs_diff(original.range.start) <= 240_000
                                    || seams::spoken_text(&item.text).chars().count()
                                        > extra.chars().count() + 1)
                                {
                                    missing = Some(vec![Word {
                                        id: String::new(),
                                        text: extra.to_owned(),
                                        start_us: original.range.end,
                                        end_us: candidate.end_us,
                                        character_timed: false,
                                    }]);
                                    joined = true;
                                    break;
                                }
                            }
                        }
                        // A detached suffix cannot distinguish a repeated first character.
                        if !corroborated && !single_edge {
                            // A single uncovered edge can be checked with the neighboring speech excluded.
                            let leading = candidate.start_us..original.range.start;
                            let trailing = original.range.end..candidate.end_us;
                            let edge = match (!leading.is_empty(), !trailing.is_empty()) {
                                (true, false) => Some((leading, false)),
                                (false, true) => Some((trailing, true)),
                                _ => None,
                            };
                            if let Some((window, trailing)) = edge
                                && let Some(extra) =
                                    seams::omitted_edge(&original.text, &candidate.text, trailing)
                                && window.end - window.start >= 120_000
                                && !cancel()
                            {
                                match recognize(window) {
                                    Ok(words)
                                        if seams::spoken_text(
                                            &words
                                                .iter()
                                                .map(|word| word.text.as_str())
                                                .collect::<String>(),
                                        ) == extra =>
                                    {
                                        missing = Some(words);
                                    }
                                    Err(_) => *asr = None,
                                    _ => {}
                                }
                            }
                        }
                    }
                    Err(_) => *asr = None,
                }
                interrupted = cancel();
            }
        }
        if interrupted {
            return Ok(false);
        }
        let mut saved = false;
        let snapshot = self.write_transaction(|state, tx| {
            let valid = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM speech_asr_conflicts f JOIN speech_chunks c ON c.id=f.chunk
                 WHERE f.chunk=?1 AND f.cue=?2 AND f.candidate=?3 AND c.status='review')",
                params![conflict.chunk, conflict.cue, conflict.data], |row| row.get::<_, bool>(0),
            )?;
            if !valid { return Ok(false); }
            tx.execute(
                "INSERT OR REPLACE INTO speech_seam_checks VALUES (?1,?2,?3,?4)",
                params![conflict.chunk, conflict.cue, conflict.data, check_version],
            )?;
            let mut changed = false;
            if corroborated || missing.is_some() {
                let current_asset = crate::timeline::find_asset(&state.current.assets, &conflict.asset)?.clone();
                let mut current = Self::read_track_document(tx, &conflict.asset, conflict.stream)?;
                let unchanged = published(&current, &candidate).zip(original.as_ref())
                    .is_some_and(|(now, old)| &now == old);
                if unchanged && source_key(&current_asset)? == conflict.source {
                    if let Some(mut words) = missing {
                        let prefix = format!("{}:recovered:", candidate.id);
                        for (index, word) in words.iter_mut().enumerate() { word.id = format!("{prefix}{index}"); }
                        let first = words.first().unwrap().start_us;
                        let end = words.last().unwrap().end_us;
                        let insert = current.words.partition_point(|word| word.end_us <= first);
                        if current.words.get(insert).is_some_and(|word| word.start_us < end)
                            || words.windows(2).any(|pair| pair[0].end_us > pair[1].start_us)
                            || current.words.iter().any(|word| word.id.starts_with(&prefix))
                        {
                            return Ok(false);
                        }
                        let lower = if joined && insert > 0 { current.words[insert-1].start_us } else {first};
                        let prior = super::super::speech_delta::capture(&current, std::iter::once((lower,end)));
                        // A sentence stop added at the truncated ASR edge would split the joined word.
                        if joined && insert > 0 && current.words[insert - 1].text.ends_with('。') {
                            current.words[insert - 1].text.pop();
                        }
                        current.words.splice(insert..insert, words.iter().cloned());
                        let origin = current_asset.media.start_us.unwrap_or(0);
                        let chunk = Chunk { id: conflict.chunk, asset: conflict.asset.clone(), stream: conflict.stream,
                            source: conflict.source.clone(), cues: Cues(vec![]),
                            start: first.saturating_sub(origin).max(0) as u64, end: end.saturating_sub(origin).max(0) as u64 };
                        Self::save_speech_document(state, tx, &chunk, &current)?;
                        state.speech = prior.and_then(|p| p.finish(&conflict.asset, conflict.stream, &current));
                        for word in &words { super::enqueue_corrected_cue(tx, &current_asset, conflict.stream, word)?; }
                        if profiles.punctuate.is_some() { Self::queue_asr_punctuation(tx, &current_asset, &chunk, &words)?; }
                        changed = true;
                    }
                    tx.execute("DELETE FROM speech_asr_conflicts WHERE chunk=?1 AND cue=?2", params![conflict.chunk, conflict.cue])?;
                    tx.execute(
                        "UPDATE speech_chunks SET status='done',error=NULL WHERE id=?1 AND status='review'
                          AND NOT EXISTS(SELECT 1 FROM speech_asr_conflicts WHERE chunk=?1)",
                        [conflict.chunk],
                    )?;
                    tx.execute("DELETE FROM speech_seam_checks WHERE chunk=?1 AND cue=?2", params![conflict.chunk,conflict.cue])?;
                }
            }
            saved = changed;
            Ok(changed)
        })?;
        if saved {
            emit(SpeechEvent::TranscriptSaved {
                change: snapshot.change,
                revision: snapshot.revision,
            });
        }
        Ok(true)
    }
}

#[test]
fn timing_backlog_includes_deferred_repairs_and_excludes_terminal_jobs() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE project(id INTEGER PRIMARY KEY,state TEXT);")
        .unwrap();
    db.execute_batch(super::SCHEMA).unwrap();
    db.execute_batch(super::PAUSES).unwrap();
    let state = || backlog(&db, "test").unwrap();
    assert_eq!(state(), None);
    db.execute_batch(
        "INSERT INTO speech_chunks(id,asset,stream,start_us,end_us,source,cues)
        VALUES(1,'a',0,0,10,'fixture','[]');
        INSERT INTO speech_pauses VALUES('a',0);",
    )
    .unwrap();
    assert_eq!(state(), Some(true));
    db.execute_batch("INSERT INTO speech_priority VALUES(1,2)")
        .unwrap();
    assert_eq!(state(), Some(false));
    for status in ["cancelled", "failed", "done", "review"] {
        db.execute("UPDATE speech_chunks SET status=?1", [status])
            .unwrap();
        assert_eq!(state(), None);
    }
    db.execute_batch("INSERT INTO speech_asr_conflicts VALUES(1,'x','{}')")
        .unwrap();
    assert_eq!(state(), Some(true));
    db.execute_batch(
        "DELETE FROM speech_pauses; INSERT INTO speech_playback_budget VALUES(1,9999999999999);",
    )
    .unwrap();
    assert_eq!(state(), Some(false));
    db.execute(
        "INSERT INTO speech_seam_checks VALUES(1,'x','{}',?1)",
        [check_version("test")],
    )
    .unwrap();
    assert_eq!(state(), None);
}
