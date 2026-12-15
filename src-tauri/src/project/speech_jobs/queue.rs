//! Writes requested by callers: create jobs, set focus and control speech attempts.
//! Picking the next runnable job and executing it belong to the runner.
use super::{
    ALIGN_BATCH_US, ANNOTATION_BATCH_US, Chunk, Connection, Cues, Error, JOINT_ALIGNMENT_MAX_US,
    OptionalExtension, Profiles, Result, Store, Word, initialize, params, punctuation, seam_repair,
    source_key, timing, unix_ms,
};

pub(super) fn enqueue_refinement(db: &Connection, chunk: &Chunk, words: Vec<Word>) -> Result<()> {
    if !words.is_empty() {
        db.execute(
            "INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues)
                    VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT DO NOTHING",
            params![
                chunk.asset,
                chunk.stream as i64,
                chunk.start as i64,
                chunk.end as i64,
                chunk.source,
                serde_json::to_string(&Cues(words))?
            ],
        )?;
    }
    Ok(())
}

impl Store {
    pub fn speech_prepare(&self) -> Result<()> {
        let snapshot = self.snapshot()?;
        // Save As produces a self-contained DELETE-mode file. Resume concurrent
        // reads and writes before launching background processing on that copy.
        self.connect(false)?
            .pragma_update(None, "journal_mode", "WAL")?;
        let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
        let mut targets = std::collections::BTreeSet::new();
        for asset in &snapshot.assets {
            targets.extend(
                asset
                    .aligned_streams
                    .iter()
                    .map(|&stream| (asset.id.as_str(), stream)),
            );
        }
        for clip in &sequence.clips {
            let asset = crate::timeline::find_asset(&snapshot.assets, &clip.source_id)?;
            targets.insert((
                asset.id.as_str(),
                clip.stream.unwrap_or(asset.media.primary_stream_index),
            ));
        }
        let mut first_error = None;
        let punctuation = Profiles::load().is_ok_and(|p| p.punctuate.is_some());
        for (asset, stream) in targets {
            if let Err(error) = self.speech_enqueue(asset, stream).and_then(|()| {
                if punctuation {
                    self.queue_punctuation(asset, stream, false)
                } else {
                    Ok(())
                }
            }) {
                first_error.get_or_insert(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    pub fn speech_enqueue(&self, id: &str, stream: usize) -> Result<()> {
        self.enqueue_speech(id, stream, false)
    }

    pub fn speech_annotate(&self, id: &str, stream: usize) -> Result<()> {
        self.enqueue_speech(id, stream, true)
    }

    fn enqueue_speech(&self, id: &str, stream: usize, annotate: bool) -> Result<()> {
        let mut db = self.connect(false)?;
        initialize(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let state = Self::read(&tx)?;
        let asset = crate::timeline::find_asset(&state.current.assets, id)?;
        let track = asset.track(stream)?;
        let source = source_key(asset)?;
        let known: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM speech_chunks WHERE asset=?1 AND stream=?2 AND source=?3 AND status!='superseded' AND cues!=?5 AND (cues='null')=?4)",
            params![id, stream as i64, source, annotate, punctuation::CUES],
            |row| row.get(0),
        )?;
        if known {
            return Ok(());
        }
        let origin = asset.media.start_us.unwrap_or(0);
        let duration =
            u64::try_from(asset.media.duration_us.or(track.duration_us).unwrap_or(0)).unwrap_or(0);
        if duration == 0 {
            return Err(Error::new("SPEECH_DURATION", "这份音频没有可用时长。"));
        }
        if annotate && !asset.aligned_streams.contains(&stream) {
            return Err(Error::new(
                "SPEECH_NO_TRANSCRIPT",
                "请先转写或导入这条轨道的字幕。",
            ));
        }
        if !annotate && asset.aligned_streams.contains(&stream) {
            let doc = Self::read_track_document(&tx, id, stream)?;
            let mut group = Vec::<Word>::new();
            let mut first = 0;
            let mut last = 0;
            let save = |group: &mut Vec<Word>, start, end| -> Result<()> {
                if !group.is_empty() {
                    tx.execute("INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues) VALUES (?1,?2,?3,?4,?5,?6)",
                        params![id, stream as i64, start as i64, end as i64, source, serde_json::to_string(&Cues(std::mem::take(group)))?])?;
                }
                Ok(())
            };
            for cue in doc.words.into_iter().filter(|word| !word.character_timed) {
                let start = cue.start_us.saturating_sub(origin).max(0) as u64;
                let end = (cue.end_us.saturating_sub(origin).max(0) as u64).min(duration);
                if end <= start || end - start > JOINT_ALIGNMENT_MAX_US as u64 {
                    continue;
                }
                if !group.is_empty() && end - first > ALIGN_BATCH_US {
                    save(&mut group, first, last)?;
                }
                if group.is_empty() {
                    first = start;
                }
                last = end;
                group.push(cue);
            }
            save(&mut group, first, last)?;
        } else {
            let start = track
                .start_us
                .unwrap_or(origin)
                .saturating_sub(origin)
                .max(0) as u64;
            let end = track
                .duration_us
                .and_then(|length| u64::try_from(length).ok())
                .map_or(duration, |length| {
                    duration.min(start.saturating_add(length))
                });
            let step = if annotate {
                ANNOTATION_BATCH_US
            } else {
                duration
            };
            for from in (start..end).step_by(step as usize) {
                let chunk: i64 = tx.query_row(
                    "INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues) VALUES (?1,?2,?3,?4,?5,?6) RETURNING id",
                    params![id, stream as i64, from as i64, from.saturating_add(step).min(end) as i64, source, if annotate { "null" } else { "[]" }], |row| row.get(0),
                )?;
                if !annotate {
                    tx.execute("INSERT INTO speech_asr_windows VALUES (?1,2)", [chunk])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn speech_focus(&self, id: &str, stream: usize, at: u64) -> Result<()> {
        let db = self.connect(false)?;
        initialize(&db)?;
        db.execute("INSERT INTO speech_focus VALUES(1,?1,?2,?3) ON CONFLICT(id) DO UPDATE SET asset=excluded.asset,stream=excluded.stream,at_us=excluded.at_us",
            params![id,stream as i64,at.min(i64::MAX as u64) as i64])?;
        Ok(())
    }

    pub fn speech_pause(&self, id: &str, stream: usize) -> Result<()> {
        self.asset(id)?.track(stream)?;
        let db = self.connect(false)?;
        initialize(&db)?;
        db.execute(
            "INSERT INTO speech_pauses VALUES (?1,?2) ON CONFLICT DO NOTHING",
            params![id, stream as i64],
        )?;
        Ok(())
    }

    pub fn speech_resume(&self, id: &str, stream: usize) -> Result<()> {
        self.asset(id)?.track(stream)?;
        let mut db = self.connect(false)?;
        initialize(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM speech_pauses WHERE asset=?1 AND stream=?2",
            params![id, stream as i64],
        )?;
        tx.execute("UPDATE speech_chunks SET status='queued',error=NULL WHERE asset=?1 AND stream=?2 AND status='cancelled'",
            params![id, stream as i64])?;
        tx.commit()?;
        Ok(())
    }

    pub fn speech_retry_failed(&self, id: &str, stream: usize) -> Result<()> {
        self.asset(id)?.track(stream)?;
        let db = self.connect(false)?;
        initialize(&db)?;
        db.execute("UPDATE speech_chunks SET status='queued',error=NULL WHERE asset=?1 AND stream=?2 AND status='failed'",
            params![id, stream as i64])?;
        Ok(())
    }

    pub fn speech_cancel(&self, id: &str, stream: usize) -> Result<()> {
        let db = self.connect(false)?;
        initialize(&db)?;
        db.execute("UPDATE speech_chunks SET status='cancelled',error=NULL WHERE asset=?1 AND stream=?2 AND status IN ('queued','running')", params![id,stream as i64])?;
        if db.query_row("SELECT NOT EXISTS(SELECT 1 FROM speech_chunks WHERE status IN ('running','queued'))",
            [], |row| row.get(0)).unwrap_or(false)
            && matches!(seam_repair::pending(&db), Ok(false))
        {
            timing::finish_paused(&self.0);
        }
        Ok(())
    }

    pub fn speech_retry(&self, id: &str, stream: usize) -> Result<()> {
        let mut db = self.connect(false)?;
        initialize(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let legacy = {
            let mut query = tx.prepare(
                "SELECT id,start_us,end_us,source FROM speech_chunks
                WHERE asset=?1 AND stream=?2 AND cues='[]' AND status='review' AND error IS NULL",
            )?;
            query
                .query_map(params![id, stream as i64], |row| {
                    Ok(Chunk {
                        id: row.get(0)?,
                        asset: id.to_owned(),
                        stream,
                        start: row.get::<_, i64>(1)?.max(0) as u64,
                        end: row.get::<_, i64>(2)?.max(0) as u64,
                        source: row.get(3)?,
                        cues: Cues(Vec::new()),
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        let has_legacy_document = !legacy.is_empty()
            && Self::read(&tx)?
                .current
                .assets
                .iter()
                .any(|asset| asset.id == id && asset.aligned_streams.contains(&stream));
        if has_legacy_document {
            let document = Self::read_track_document(&tx, id, stream)?;
            for chunk in legacy {
                let prefix = format!("speech:{}:", chunk.id);
                let coarse: Vec<_> = document
                    .words
                    .iter()
                    .filter(|word| !word.character_timed && word.id.starts_with(&prefix))
                    .cloned()
                    .collect();
                if !coarse.is_empty() {
                    enqueue_refinement(&tx, &chunk, coarse)?;
                    tx.execute(
                        "UPDATE speech_chunks SET status='done' WHERE id=?1",
                        [chunk.id],
                    )?;
                }
            }
        }
        tx.execute("UPDATE speech_chunks SET status='queued',error=NULL WHERE asset=?1 AND stream=?2 AND status IN ('failed','cancelled','review')", params![id,stream as i64])?;
        tx.commit()?;
        Ok(())
    }

    pub fn speech_retry_cues(&self, id: &str, stream: usize, cue_ids: &[String]) -> Result<()> {
        let mut db = self.connect(false)?;
        initialize(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let state = Self::read(&tx)?;
        let asset = crate::timeline::find_asset(&state.current.assets, id)?;
        asset.track(stream)?;
        let source = source_key(asset)?;
        let origin = asset.media.start_us.unwrap_or(0);
        let document = Self::read_track_document(&tx, id, stream)?;
        for cue in document
            .words
            .iter()
            .filter(|cue| !cue.character_timed && cue_ids.contains(&cue.id))
        {
            let start = cue.start_us.saturating_sub(origin).max(0);
            let end = cue.end_us.saturating_sub(origin).max(0);
            if end <= start || end - start > JOINT_ALIGNMENT_MAX_US {
                return Err(Error::new(
                    "ALIGNMENT_REQUIRED",
                    "这句没有可供对齐的有效时间范围，或超过 30 秒。",
                ));
            }
            let pending: Option<i64> = tx.query_row(
                "SELECT c.id FROM speech_chunks c WHERE c.asset=?1 AND c.stream=?2 AND c.source=?3
                 AND c.start_us<=?4 AND c.end_us>=?5 AND c.status IN ('queued','running')
                 AND (c.status='running' OR json_array_length(c.cues)=1)
                 AND EXISTS (SELECT 1 FROM json_each(c.cues) WHERE json_extract(value,'$.id')=?6)
                 ORDER BY c.status='running' DESC,c.end_us-c.start_us LIMIT 1",
                params![id,stream as i64,source,start,end,cue.id], |row| row.get(0),
            ).optional()?;
            let chunk = match pending {
                Some(chunk) => chunk,
                None => tx.query_row(
                    "INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues) VALUES (?1,?2,?3,?4,?5,?6)
                    ON CONFLICT(asset,stream,start_us,end_us,source,cues) DO UPDATE SET status='queued',error=NULL RETURNING id",
                    params![id,stream as i64,start,end,source,serde_json::to_string(&[cue])?], |row| row.get::<_,i64>(0),
                )?,
            };
            tx.execute("INSERT INTO speech_priority VALUES(?1,2) ON CONFLICT(chunk) DO UPDATE SET priority=2",[chunk])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn speech_playback_busy(&self, busy: bool) -> Result<()> {
        let db = self.connect(false)?;
        initialize(&db)?;
        db.execute("INSERT INTO speech_playback_budget VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET busy_until_ms=excluded.busy_until_ms",
            [if busy { unix_ms() + 1800 } else { 0 }])?;
        Ok(())
    }

    pub fn speech_editor_active(&self, active: bool) -> Result<()> {
        let db = self.connect(false)?;
        initialize(&db)?;
        db.execute("INSERT INTO speech_editor_lease VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET active_until_ms=excluded.active_until_ms",
            [if active { unix_ms() + 35_000 } else { 0 }])?;
        Ok(())
    }
}
