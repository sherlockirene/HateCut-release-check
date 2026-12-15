//! Claiming and scheduling. Preserve the project-wide lock and generation
//! fences; each request delegates model work and writeback to the stages.
use super::super::background;
use super::{
    ASR_BLOCKED, AlignmentRequest, Chunk, Connection, Cues, Error, JOINT_ALIGNMENT_MAX_US,
    OptionalExtension, Profiles, Result, SpeechEvent, Store, initialize, instance, params,
    pcm_windows, pipeline, punctuation, seam_repair, timing, units, unix_ms,
};
use std::{
    fs::OpenOptions,
    time::{Duration, Instant},
};

fn runnable_sql() -> String {
    format!(
        "SELECT EXISTS(
    SELECT 1 FROM speech_chunks c LEFT JOIN speech_pauses paused USING(asset,stream)
    LEFT JOIN speech_priority p ON p.chunk=c.id
    WHERE c.status='queued' AND (paused.asset IS NULL OR p.priority=2) AND NOT ({ASR_BLOCKED})
)"
    )
}
fn still_pending(db: &Connection, ids: &[i64]) -> Result<bool> {
    let wanted = serde_json::to_string(ids)?;
    Ok(db.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM speech_chunks c WHERE id IN (SELECT value FROM json_each(?1)) AND status IN ('queued','running') AND NOT ({ASR_BLOCKED}))"),
        [wanted], |r| r.get(0),
    )?)
}

impl Store {
    pub(in crate::project) fn await_alignment(
        &self,
        requests: &[AlignmentRequest<'_>],
        interactive: bool,
    ) -> Result<()> {
        if requests.is_empty() {
            return Ok(());
        }
        let mut db = self.connect(false)?;
        initialize(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut ids = Vec::new();
        for request in requests {
            let origin = request.asset.media.start_us.unwrap_or(0);
            let start = request.cue.start_us.saturating_sub(origin).max(0);
            let end = request.cue.end_us.saturating_sub(origin).max(0);
            if end <= start
                || end - start > JOINT_ALIGNMENT_MAX_US
                || units(&request.cue.text).is_none()
            {
                return Err(Error::new(
                    "ALIGNMENT_REQUIRED",
                    "这段字幕无法可靠进行中文字级对齐。",
                ));
            }
            let id = tx
                .query_row(
                    "SELECT id FROM speech_chunks c WHERE asset=?1 AND stream=?2 AND source=?3
                 AND start_us<=?4 AND end_us>=?5 AND status IN ('queued','running')
                 AND (NOT ?10 OR status='running' OR json_array_length(cues)=1)
                 AND EXISTS (SELECT 1 FROM json_each(c.cues)
                     WHERE json_extract(value,'$.id')=?6 AND json_extract(value,'$.text')=?7
                       AND json_extract(value,'$.startUs')=?8 AND json_extract(value,'$.endUs')=?9)
                 ORDER BY status='running' DESC, end_us-start_us LIMIT 1",
                    params![
                        request.asset.id,
                        request.stream as i64,
                        request.source,
                        start,
                        end,
                        request.cue.id,
                        request.cue.text,
                        request.cue.start_us,
                        request.cue.end_us,
                        interactive
                    ],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?;
            let id = match id {
                Some(id) => id,
                None => tx.query_row(
                    "INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues) VALUES (?1,?2,?3,?4,?5,?6)
                     ON CONFLICT(asset,stream,start_us,end_us,source,cues)
                     DO UPDATE SET status='queued',error=NULL RETURNING id",
                    params![request.asset.id, request.stream as i64, start, end, request.source,
                        serde_json::to_string(&[request.cue])?], |row| row.get(0),
                )?,
            };
            tx.execute(
                "INSERT INTO speech_priority VALUES(?1,?2) ON CONFLICT(chunk)
                DO UPDATE SET priority=MAX(priority,excluded.priority)",
                params![id, if interactive { 2 } else { 1 }],
            )?;
            ids.push(id);
        }
        tx.commit()?;
        if interactive {
            let path = self.0.clone();
            let requested = ids.clone();
            let (send, receive) = std::sync::mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("interactive-alignment".into())
                .spawn(move || {
                    let result = (|| -> Result<()> {
                        let store = Store::open(&path)?;
                        let db = store.connect(false)?;
                        while still_pending(&db, &requested)? {
                            store.speech_run_desktop()?;
                            if still_pending(&db, &requested)? {
                                std::thread::sleep(Duration::from_millis(120));
                            }
                        }
                        Ok(())
                    })();
                    let _ = send.send(result);
                })
                .map_err(|error| Error::new("SPEECH_IO", error.to_string()))?;
            while still_pending(&db, &ids)? {
                match receive.recv_timeout(Duration::from_millis(120)) {
                    Ok(result) => {
                        result?;
                        break;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(Error::new("SPEECH_WORKER", "字级对齐线程已退出。"));
                    }
                }
            }
        } else {
            while still_pending(&db, &ids)? {
                self.run_speech_queue(Some(&ids), false, &|_| {}, None, None)?;
                if still_pending(&db, &ids)? {
                    std::thread::sleep(Duration::from_millis(120));
                }
            }
        }
        let blocked = db.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM speech_chunks c WHERE c.id IN
                (SELECT value FROM json_each(?1)) AND c.status='queued' AND ({ASR_BLOCKED}))"
            ),
            [serde_json::to_string(&ids)?],
            |row| row.get::<_, bool>(0),
        )?;
        if blocked {
            return Err(Error::new(
                "ALIGNMENT_REQUIRED",
                "请先确认这段的转写正文，再进行逐字剪辑。",
            ));
        }
        let error: Option<String> = db.query_row(
            "SELECT error FROM speech_chunks WHERE id IN (SELECT value FROM json_each(?1)) AND status='failed' AND error IS NOT NULL LIMIT 1",
            [serde_json::to_string(&ids)?], |r| r.get(0),
        ).optional()?;
        if let Some(error) = error {
            return Err(Error::new("ALIGNMENT_REQUIRED", error));
        }
        Ok(())
    }

    pub fn speech_run(&self) -> Result<()> {
        self.run_speech_queue(None, false, &|_| {}, None, None)
    }

    pub(crate) fn speech_run_measured(&self, emit: impl Fn(SpeechEvent)) -> Result<()> {
        self.run_speech_queue(None, false, &emit, None, None)
    }

    pub fn speech_run_desktop(&self) -> Result<()> {
        self.run_speech_queue(None, true, &|_| {}, None, None)
    }

    pub(crate) fn speech_pending(&self) -> Result<bool> {
        let db = self.connect(false)?;
        if !db.table_exists(None, "speech_chunks")? {
            return Ok(false);
        }
        let queued: bool = db.query_row(&runnable_sql(), [], |r| r.get(0))?;
        Ok(queued
            || db.query_row(
                "SELECT EXISTS(SELECT 1 FROM speech_chunks WHERE status='running')",
                [],
                |r| r.get::<_, bool>(0),
            )?)
    }

    // Called only by the desktop lease holder after all claimed lanes publish.
    // Preserve retryable rows and completed work. Explicit manual requests must
    // not bypass this project-wide pause on the next open.
    fn park_audio(db: &Connection) -> Result<bool> {
        let tx = db.unchecked_transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO speech_pauses(asset,stream)
          SELECT DISTINCT asset,stream FROM speech_chunks WHERE status='queued'",
            [],
        )?;
        tx.execute(
            "UPDATE speech_priority SET priority=1 WHERE priority=2 AND chunk IN
            (SELECT id FROM speech_chunks WHERE status='queued')",
            [],
        )?;
        let pending = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM speech_chunks WHERE status='queued')",
            [],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(pending)
    }

    pub(crate) fn speech_run_with_events(
        &self,
        work: &background::Work,
        emit: impl Fn(SpeechEvent) + Send + Sync + 'static,
    ) -> Result<()> {
        let feedback: pipeline::Feedback = std::sync::Arc::new(emit);
        self.run_speech_queue(
            None,
            true,
            feedback.as_ref(),
            Some(feedback.clone()),
            Some(work),
        )
    }

    fn run_speech_queue(
        &self,
        until: Option<&[i64]>,
        keep_warm: bool,
        emit: &dyn Fn(SpeechEvent),
        feedback: Option<pipeline::Feedback>,
        desktop: Option<&background::Work>,
    ) -> Result<()> {
        let _windows = pcm_windows::scope();
        let mut window_generation = None;
        let _timings = (crate::speech::performance::available() || crate::perf::scope::active())
            .then(|| crate::speech::performance::enter(&self.0));
        let cache = crate::pcm_cache::directory(&self.0);
        std::fs::create_dir_all(&cache).map_err(|e| Error::new("SPEECH_IO", e.to_string()))?;
        let guard = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.0.with_extension("speech.lock"))
            .map_err(|e| Error::new("SPEECH_IO", e.to_string()))?;
        match guard.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
            Err(e) => return Err(Error::new("SPEECH_IO", e.to_string())),
        }
        struct Reset<'a>(Option<&'a background::Work>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                if let Some(w) = self.0 {
                    w.speech.store(false, std::sync::atomic::Ordering::Release);
                }
            }
        }
        let _reset = Reset(desktop);
        let db = self.connect(false)?;
        initialize(&db)?;
        db.execute(
            "UPDATE speech_chunks SET status='queued' WHERE status='running'",
            [],
        )?;
        db.execute("DELETE FROM speech_alignment_activity", [])?;
        if desktop.is_some_and(|w| w.stopped()) {
            Self::park_audio(&db)?;
            return Ok(());
        }
        let queued: bool = db.query_row(&runnable_sql(), [], |row| row.get(0))?;
        if !queued
            && (!keep_warm || self.snapshot()?.assets.is_empty())
            && !seam_repair::pending(&db)?
        {
            return Ok(());
        }
        let _usage = crate::components::usage_guard()?;
        let mut profiles = match Profiles::load() {
            Ok(profiles) => profiles,
            Err(error) => {
                db.execute(
                    "UPDATE speech_chunks SET status='failed',error=?1 WHERE status='queued'
                    AND (NOT EXISTS(SELECT 1 FROM speech_pauses p WHERE p.asset=speech_chunks.asset AND p.stream=speech_chunks.stream)
                      OR EXISTS(SELECT 1 FROM speech_priority p WHERE p.chunk=speech_chunks.id AND p.priority=2))",
                    [&error.message],
                )?;
                return Err(error);
            }
        };
        profiles.bind_timings();
        // The project lock is held, and every spawned lane will be joined
        // before this scope ends, even on a failed publication.
        let timing = timing::Queue::new(&self.0);
        let (mut asr, mut alignment, mut punc, mut vad) = (None, None, None, None);
        let mut idle_since = Instant::now();
        let mut prewarm_attempted = false;
        let mut pipe = pipeline::Pipeline::default();
        loop {
            crate::perf::scope::check()?;
            if desktop.is_some_and(|w| w.stopped()) {
                // Finish claimed FA/punctuation in normal publication order, but
                // cancel speculative inputs, take no new claims and skip warmup.
                pipe.reset();
                while pipe.drain(self, &db, None, &mut punc, &mut alignment, emit)? {}
                let parked = Self::park_audio(&db)?;
                if timing.active() {
                    timing.drain(parked);
                }
                break;
            }
            if let Some(ids) = until
                && !still_pending(&db, ids)?
            {
                break;
            }

            let row = db
                .query_row(
                    &format!("SELECT c.id,c.asset,c.stream,c.start_us,c.end_us,c.source,c.cues,COALESCE((SELECT value FROM speech_generation WHERE id=1),0)
                 FROM speech_chunks c LEFT JOIN speech_focus f ON f.id=1
                 LEFT JOIN speech_priority p ON c.id=p.chunk
                 LEFT JOIN speech_playback_budget b ON b.id=1
                 LEFT JOIN speech_pauses paused ON paused.asset=c.asset AND paused.stream=c.stream
                 WHERE c.status='queued' AND (paused.asset IS NULL OR p.priority=2) AND NOT ({ASR_BLOCKED})
                   AND (COALESCE(p.priority,0)=2 OR COALESCE(b.busy_until_ms,0)<=?1)
                 ORDER BY COALESCE(p.priority,0) DESC, CASE WHEN c.asset=f.asset AND c.stream=f.stream THEN 0 ELSE 1 END,
                      CASE WHEN c.asset=f.asset AND c.stream=f.stream
                        THEN MAX(c.start_us-f.at_us, f.at_us-c.end_us,0) ELSE 0 END,
                      c.start_us, c.cues='[]', c.id LIMIT 1"),
                    [unix_ms()],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get::<_,String>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, i64>(4)?,
                            r.get::<_,String>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, i64>(7)?,
                        ))
                    },
                )
                .optional()?;
            // Only wait for a busy lane when admitting its next request. A
            // finished ASR must never wait behind the previous alignment.
            let kind = row.as_ref().map(|r| r.6.as_str());
            if pipe.drain(self, &db, kind, &mut punc, &mut alignment, emit)? {
                continue;
            }
            let Some((id, asset, stream, start, end, source, cues, generation)) = row else {
                pipe.reset();
                if let Some(work) = desktop
                    && seam_repair::pending(&db)?
                {
                    work.speech
                        .store(true, std::sync::atomic::Ordering::Release);
                }
                if until.is_none()
                    && self.check_next_seam(&db, &cache, &profiles, &mut asr, emit, &timing)?
                {
                    idle_since = Instant::now();
                    continue;
                }
                pcm_windows::clear();
                let queued: bool = db.query_row(&runnable_sql(), [], |r| r.get(0))?;
                // drain(), reset() and seam verification above must have all
                // run before deciding the last job has finished. Playback
                // budget can temporarily hide queued rows and seam retries.
                if !queued && timing.active() {
                    match seam_repair::backlog(&db, &profiles.transcribe.model) {
                        Ok(None) => timing.drain(false),
                        Ok(Some(true)) => timing.drain(true),
                        _ => {} // still runnable, or no definitive snapshot
                    }
                }
                if !queued && let Some(work) = desktop {
                    work.speech
                        .store(false, std::sync::atomic::Ordering::Release);
                    if work.detached() {
                        break;
                    }
                }
                let editor_open: bool = keep_warm
                    && db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM speech_editor_lease WHERE active_until_ms>?1)",
                        [unix_ms()],
                        |row| row.get(0),
                    )?;
                if keep_warm
                    && !queued
                    && !prewarm_attempted
                    && !profiles.align.missing
                    && alignment.is_none()
                {
                    let buffered: bool = db.query_row(
                        "SELECT NOT EXISTS(SELECT 1 FROM speech_playback_budget WHERE busy_until_ms>?1)
                                AND NOT EXISTS(SELECT 1 FROM speech_pauses)",
                        [unix_ms()], |row| row.get(0),
                    )?;
                    if buffered {
                        prewarm_attempted = true;
                        instance(&mut alignment, &profiles.align)?;
                    }
                }
                if queued
                    || keep_warm && (editor_open || idle_since.elapsed() < Duration::from_secs(15))
                {
                    std::thread::sleep(Duration::from_millis(120));
                    continue;
                }
                break;
            };
            if db.execute(
                "UPDATE speech_chunks SET status='running' WHERE id=?1 AND status='queued'
                 AND COALESCE((SELECT value FROM speech_generation WHERE id=1),0)=?3
                 AND (NOT EXISTS(SELECT 1 FROM speech_pauses p WHERE p.asset=speech_chunks.asset AND p.stream=speech_chunks.stream)
                   OR EXISTS(SELECT 1 FROM speech_priority p WHERE p.chunk=?1 AND p.priority=2))
                 AND (COALESCE((SELECT priority FROM speech_priority WHERE chunk=?1),0)=2
                   OR COALESCE((SELECT busy_until_ms FROM speech_playback_budget WHERE id=1),0)<=?2)",
                params![id, unix_ms(), generation],
            )? == 0 {
                continue;
            }
            if let Some(work) = desktop {
                work.speech
                    .store(true, std::sync::atomic::Ordering::Release);
            }
            timing.claim();
            if window_generation.replace(generation) != Some(generation) {
                pcm_windows::clear();
            }
            let punctuation_job = cues == punctuation::CUES;
            let mut chunk = Chunk {
                id,
                asset,
                stream: stream as usize,
                start: start as u64,
                end: end as u64,
                source,
                cues: if cues == "null" || punctuation_job {
                    Cues(Vec::new())
                } else {
                    serde_json::from_str(&cues)?
                },
            };
            let _trace = crate::perf::timeline::task(
                chunk.id,
                chunk.stream,
                chunk.start..chunk.end,
                if punctuation_job {
                    "punctuate"
                } else if chunk.cues.0.is_empty() {
                    "asr"
                } else {
                    "align"
                },
            );
            // A warm editor worker can outlive component installation.
            if let Ok(current) = Profiles::load() {
                if profiles.punctuate != current.punctuate {
                    punc = None;
                }
                if profiles.align != current.align {
                    alignment = None;
                }
                if profiles.transcribe != current.transcribe {
                    asr = None;
                }
                if profiles.vad != current.vad {
                    vad = None;
                }
                current.bind_timings();
                profiles = current;
            }
            if punctuation_job {
                if until.is_none() && pipe.punctuate(self, &chunk, generation, &profiles, &mut punc)
                {
                    idle_since = Instant::now();
                    continue;
                }
                if let Err(error) = self.punctuate_chunk(&db, &chunk, &profiles, &mut punc, emit) {
                    if error.code == "PROJECT_BUSY" {
                        return Err(error);
                    }
                    punc = None;
                    db.execute("UPDATE speech_chunks SET status='failed',error=?2 WHERE id=?1 AND status='running'", params![id,error.message])?;
                }
                idle_since = Instant::now();
                continue;
            }
            if until.is_none()
                && !chunk.cues.0.is_empty()
                && pipe.align(
                    self,
                    &chunk,
                    generation,
                    &profiles,
                    &mut alignment,
                    feedback.clone(),
                )
            {
                idle_since = Instant::now();
                continue;
            }
            let result = self.speech_chunk(
                &db,
                &cache,
                &mut chunk,
                &profiles,
                &mut vad,
                &mut asr,
                &mut alignment,
                None,
                &mut pipe,
                until.is_none(),
                emit,
            );
            if let Err(error) = result {
                pipe.reset();
                pcm_windows::clear();
                // The next worker reclaims running chunks. A busy database is
                // not a model failure and must not consume the user's retry.
                if error.code == "PROJECT_BUSY" {
                    return Err(error);
                }
                asr = None;
                vad = None;
                alignment = None;
                db.execute("UPDATE speech_chunks SET status='failed',error=?2 WHERE id=?1 AND status='running'", params![id,error.message])?;
            }
            db.execute(
                "DELETE FROM speech_priority WHERE chunk=?1 AND NOT EXISTS
                (SELECT 1 FROM speech_chunks WHERE id=?1 AND status='queued')",
                [id],
            )?;
            idle_since = Instant::now();
        }
        Ok(())
    }
}
