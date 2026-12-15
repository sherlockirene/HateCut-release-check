//! Read-side views of speech processing for CLI, desktop and document progress.
//! Status and document info use one way to read the same SQLite snapshot.
use super::{
    ASR_BLOCKED, AlignmentInterval, Error, OptionalExtension, Result, Serialize, Store, initialize,
    params, punctuation,
};

#[derive(Serialize)]
struct SpeechCounts {
    queued: usize,
    running: usize,
    done: usize,
    failed: usize,
    cancelled: usize,
    review: usize,
}

impl SpeechCounts {
    fn from_row(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            queued: row.get::<_, i64>(offset)? as usize,
            running: row.get::<_, i64>(offset + 1)? as usize,
            done: row.get::<_, i64>(offset + 2)? as usize,
            failed: row.get::<_, i64>(offset + 3)? as usize,
            cancelled: row.get::<_, i64>(offset + 4)? as usize,
            review: row.get::<_, i64>(offset + 5)? as usize,
        })
    }

    fn excluding(&self, other: &Self) -> Self {
        Self {
            queued: self.queued - other.queued,
            running: self.running - other.running,
            done: self.done - other.done,
            failed: self.failed - other.failed,
            cancelled: self.cancelled - other.cancelled,
            review: self.review - other.review,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpeechIssue {
    stage: &'static str,
    start_us: i64,
    end_us: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechStatus {
    asset_id: String,
    stream: usize,
    kind: &'static str,
    transcribe_pending: usize,
    transcribed_us: i64,
    transcription_total_us: i64,
    paused: bool,
    manual_queued: i64,
    manual_running: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    running_kind: Option<&'static str>,
    #[serde(flatten)]
    total: SpeechCounts,
    transcription: SpeechCounts,
    alignment: SpeechCounts,
    emotions: SpeechCounts,
    punctuation: SpeechCounts,
    reviewed: i64,
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue: Option<SpeechIssue>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    aligning: Vec<AlignmentInterval>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechCueStatus {
    asset_id: String,
    stream: usize,
    cue_id: String,
    state: String,
    reason_code: Option<String>,
    reason: Option<String>,
}

impl Store {
    pub(in crate::project) fn transcription_progress(
        db: &rusqlite::Connection,
    ) -> Result<serde_json::Value> {
        let jobs = Self::speech_status_from(db)?;
        let progress=jobs.iter()
            .filter(|job|job.transcription_total_us>0)
            .map(|job|serde_json::json!({
                "assetId":job.asset_id, "stream":job.stream,
                "processedMs":job.transcribed_us/1000, "totalMs":job.transcription_total_us/1000,
                "paused":job.paused, "failed":job.transcription.failed, "review":job.transcription.review
            })).collect::<Vec<_>>();
        Ok(progress.into())
    }

    pub fn speech_status(&self) -> Result<Vec<SpeechStatus>> {
        let mut connection = self.connect(false)?;
        let tx = connection.transaction()?;
        Self::speech_status_from(&tx)
    }

    fn speech_status_from(db: &rusqlite::Connection) -> Result<Vec<SpeechStatus>> {
        let has_pauses: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='speech_pauses')",
            [],
            |row| row.get(0),
        )?;
        let exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='speech_chunks' AND type='table')",
            [], |row| row.get(0))?;
        if !exists {
            return Ok(Vec::new());
        }
        let pauses = if has_pauses {
            "SELECT asset,stream FROM speech_pauses"
        } else {
            "SELECT NULL AS asset,NULL AS stream WHERE 0"
        };
        let has_priority: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='speech_priority')",
            [],
            |row| row.get(0),
        )?;
        let manual = if has_priority {
            "SELECT chunk FROM speech_priority WHERE priority=2"
        } else {
            "SELECT NULL AS chunk WHERE 0"
        };
        let has_reviews: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='speech_review_decisions')",
            [],
            |row| row.get(0),
        )?;
        let resolved = if has_reviews {
            "SELECT c.asset,c.stream,count(*) total FROM speech_review_decisions d
             JOIN speech_chunks c ON c.id=d.chunk GROUP BY c.asset,c.stream"
        } else {
            "SELECT NULL asset,NULL stream,0 total WHERE 0"
        };
        let sql = format!(
            "WITH pauses AS ({pauses}), resolved AS ({resolved}), visible AS (SELECT c.* FROM speech_chunks c WHERE NOT ({ASR_BLOCKED})) SELECT c.asset,c.stream,
                SUM(status='queued'),SUM(status='running'),SUM(status='done'),
                SUM(status='failed'),SUM(status='cancelled'),SUM(status='review'),
                SUM(cues='[]' AND status='queued'),SUM(cues='[]' AND status='running'),
                SUM(cues='[]' AND status='done'),SUM(cues='[]' AND status='failed'),
                SUM(cues='[]' AND status='cancelled'),SUM(cues='[]' AND status='review'),
                MAX(cues='[]'),
                SUM(cues='null' AND status='queued'),SUM(cues='null' AND status='running'),
                SUM(cues='null' AND status='done'),SUM(cues='null' AND status='failed'),
                SUM(cues='null' AND status='cancelled'),SUM(cues='null' AND status='review'),
                SUM(cues=?1 AND status='queued'),SUM(cues=?1 AND status='running'),
                SUM(cues=?1 AND status='done'),SUM(cues=?1 AND status='failed'),
                SUM(cues=?1 AND status='cancelled'),SUM(cues=?1 AND status='review'), paused.asset IS NOT NULL, COALESCE(r.total,0),
                SUM(CASE WHEN cues='[]' AND status IN ('done','review') THEN end_us-start_us ELSE 0 END),
                SUM(CASE WHEN cues='[]' THEN end_us-start_us ELSE 0 END),
                SUM(m.chunk IS NOT NULL AND status='queued'), SUM(m.chunk IS NOT NULL AND status='running')
             FROM visible c LEFT JOIN ({manual}) m ON m.chunk=c.id LEFT JOIN pauses paused USING(asset,stream) LEFT JOIN resolved r USING(asset,stream)
             WHERE status!='superseded' GROUP BY c.asset,c.stream ORDER BY c.asset,c.stream"
        );
        let mut query = db.prepare(&sql)?;
        let rows = query.query_map([punctuation::CUES], |row| {
            let total = SpeechCounts::from_row(row, 2)?;
            let transcription = SpeechCounts::from_row(row, 8)?;
            let emotions = SpeechCounts::from_row(row, 15)?;
            let punctuation = SpeechCounts::from_row(row, 21)?;
            let alignment = total
                .excluding(&transcription)
                .excluding(&emotions)
                .excluding(&punctuation);
            let running_kind = if transcription.running > 0 {
                Some("transcribe")
            } else if alignment.running > 0 {
                Some("align")
            } else if emotions.running > 0 {
                Some("annotate")
            } else if punctuation.running > 0 {
                Some("punctuate")
            } else {
                None
            };
            Ok(SpeechStatus {
                asset_id: row.get(0)?,
                stream: row.get::<_, i64>(1)? as usize,
                kind: if row.get::<_, bool>(14)? {
                    "transcribe"
                } else {
                    "align"
                },
                transcribe_pending: if row.get::<_, bool>(27)? {
                    0
                } else {
                    transcription.queued + transcription.running
                },
                paused: row.get(27)?,
                manual_queued: row.get(31)?,
                manual_running: row.get(32)?,
                running_kind,
                total,
                transcription,
                alignment,
                emotions,
                punctuation,
                reviewed: row.get(28)?,
                transcribed_us: row.get(29)?,
                transcription_total_us: row.get(30)?,
                error: None,
                issue: None,
                aligning: Vec::new(),
            })
        })?;
        let mut status = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        let mut diagnostics = db.prepare(
            "SELECT CASE cues WHEN '[]' THEN 'transcribe' WHEN 'null' THEN 'annotate'
                        WHEN ?3 THEN 'punctuate' ELSE 'align' END, start_us,end_us,error
             FROM speech_chunks WHERE asset=?1 AND stream=?2 AND status IN ('failed','review') AND error IS NOT NULL
             ORDER BY status='failed' DESC,id DESC LIMIT 1",
        )?;
        for job in status
            .iter_mut()
            .filter(|job| job.total.failed > 0 || job.total.review > 0)
        {
            if let Some((stage, start_us, end_us, message)) = diagnostics
                .query_row(
                    params![job.asset_id, job.stream as i64, punctuation::CUES],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?
            {
                job.issue = Some(SpeechIssue {
                    stage: match stage.as_str() {
                        "transcribe" => "transcribe",
                        "annotate" => "annotate",
                        "punctuate" => "punctuate",
                        _ => "align",
                    },
                    start_us,
                    end_us,
                });
                job.error = Some(message);
            }
        }
        let activity_exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='speech_alignment_activity')",
            [],
            |row| row.get(0),
        )?;
        if activity_exists {
            let mut activity = db.prepare(
                "SELECT c.asset,c.stream,a.intervals FROM speech_alignment_activity a
                JOIN speech_chunks c ON c.id=a.chunk WHERE c.status='running'",
            )?;
            let rows = activity.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (asset, stream, intervals) = row?;
                if let Some(job) = status
                    .iter_mut()
                    .find(|job| job.asset_id == asset && job.stream == stream as usize)
                {
                    job.aligning = serde_json::from_str(&intervals)?;
                }
            }
        }
        Ok(status)
    }

    pub fn speech_cues(&self) -> Result<Vec<SpeechCueStatus>> {
        let db = self.connect(false)?;
        let ready: bool = db.query_row("SELECT count(*)=2 FROM sqlite_master WHERE name IN ('speech_chunks','track_documents')", [], |row| row.get(0))?;
        if !ready {
            return Ok(Vec::new());
        }
        let has_failures: bool = db.query_row(
            "SELECT count(*)=2 FROM sqlite_master WHERE name IN ('speech_cue_failures','speech_review_decisions')",
            [],
            |row| row.get(0),
        )?;
        if !has_failures {
            initialize(&db)?;
        }
        let mut query = db.prepare(
            &format!("WITH candidates AS (
                SELECT c.id, c.asset,c.stream,json_extract(cue.value,'$.id') cue_id,c.status,c.error
                FROM speech_chunks c, json_each(c.cues) cue
                WHERE c.status IN ('review','failed','cancelled','queued','running') AND NOT ({ASR_BLOCKED})
                  AND NOT EXISTS(SELECT 1 FROM speech_review_decisions d WHERE d.chunk=c.id AND d.cue=json_extract(cue.value,'$.id'))
                UNION ALL
                SELECT c.id,c.asset,c.stream,d.cue,'confirmed',NULL
                FROM speech_review_decisions d JOIN speech_chunks c ON c.id=d.chunk
                WHERE c.cues NOT IN ('[]','null','{{}}') AND d.cue!=''
                UNION ALL
                SELECT c.id,c.asset,c.stream,json_extract(word.value,'$.id'),c.status,c.error
                FROM speech_chunks c JOIN track_documents d ON c.asset=d.asset_id AND c.stream=d.stream,
                     json_each(d.data,'$.words') word
                WHERE c.cues='[]' AND c.status='review' AND c.error IS NULL
                  AND json_extract(word.value,'$.id') GLOB 'speech:'||c.id||':*'
                  AND NOT COALESCE(json_extract(word.value,'$.characterTimed'),0)
            ), latest AS (
                SELECT *, row_number() OVER (PARTITION BY asset,stream,cue_id
                    ORDER BY (status IN ('queued','running')) DESC,id DESC) rank FROM candidates
            ), coarse AS MATERIALIZED (
                SELECT d.asset_id,d.stream,json_extract(word.value,'$.id') cue_id
                FROM track_documents d, json_each(d.data,'$.words') word
                WHERE NOT COALESCE(json_extract(word.value,'$.characterTimed'),0)
            )
            SELECT c.asset,c.stream,c.cue_id,c.status,
                CASE WHEN c.status IN ('cancelled','confirmed') THEN NULL
                     WHEN f.code IS NOT NULL THEN f.code
                     WHEN c.status='failed' THEN 'model_error' ELSE 'unknown' END,
                CASE WHEN c.status IN ('cancelled','confirmed') THEN NULL
                     ELSE COALESCE(f.reason, c.error, '旧任务未记录原因。') END
            FROM latest c JOIN coarse word ON word.asset_id=c.asset AND word.stream=c.stream AND word.cue_id=c.cue_id
            LEFT JOIN speech_cue_failures f ON f.chunk=c.id AND f.cue=c.cue_id
            WHERE c.rank=1 AND c.status IN ('review','failed','cancelled','confirmed')
            ORDER BY c.asset,c.stream,c.cue_id"),
        )?;
        let rows = query
            .query_map([], |row| {
                Ok(SpeechCueStatus {
                    asset_id: row.get(0)?,
                    stream: row.get::<_, i64>(1)? as usize,
                    cue_id: row.get(2)?,
                    state: row.get(3)?,
                    reason_code: row.get(4)?,
                    reason: row.get(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub(crate) fn perf_counts(&self, id: &str, stream: usize) -> Result<serde_json::Value> {
        let job = self
            .speech_status()?
            .into_iter()
            .find(|job| job.asset_id == id && job.stream == stream)
            .ok_or_else(|| Error::new("PERF_EMPTY", "语音队列没有可比较的任务。"))?;
        Ok(serde_json::to_value(job.total)?)
    }

    // Diagnostic stores only: keep worker error text and cue contents private.
    pub(crate) fn perf_issues(&self, id: &str, stream: usize) -> Result<serde_json::Value> {
        let db = self.connect(false)?;
        let mut s=db.prepare("SELECT status,CASE cues WHEN '[]' THEN 'asr' WHEN 'null' THEN 'annotate' WHEN ?3 THEN 'punctuate' ELSE 'align' END,start_us,end_us
            FROM speech_chunks WHERE asset=?1 AND stream=?2 AND status IN ('failed','review','cancelled')
            ORDER BY start_us,end_us,status")?;
        let rows=s.query_map(params![id,stream as i64,punctuation::CUES],|r|{
            Ok(serde_json::json!({"status":r.get::<_,String>(0)?,"lane":r.get::<_,String>(1)?,"startUs":r.get::<_,i64>(2)?,"endUs":r.get::<_,i64>(3)?}))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(serde_json::Value::Array(rows))
    }

    pub(crate) fn perf_cuts(&self, id: &str, stream: usize) -> Result<Vec<(i64, i64)>> {
        let db = self.connect(false)?;
        let mut s=db.prepare("SELECT c.start_us,c.end_us FROM speech_chunks c JOIN speech_asr_windows w ON c.id=w.chunk
            WHERE c.asset=?1 AND c.stream=?2 AND c.status!='superseded' ORDER BY 1,2")?;
        Ok(s.query_map(params![id, stream as i64], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    }
}
