use super::{Error, Result, Store, punctuation};
use rusqlite::{Connection, params};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechIssuePage {
    items: Vec<SpeechIssue>,
    total: u64,
    next_offset: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpeechIssue {
    id: i64,
    start_us: i64,
    end_us: i64,
    reason: Option<String>,
    targets: Vec<SpeechIssueTarget>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpeechIssueTarget {
    cue_id: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    current: Option<String>,
    start_us: i64,
    end_us: i64,
    reason: Option<String>,
}

fn has_table(db: &Connection, name: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?1 AND type='table')",
        [name],
        |row| row.get(0),
    )?)
}

impl Store {
    pub fn speech_issues(
        &self,
        asset_id: &str,
        stream: usize,
        stage: &str,
        state: &str,
        offset: u64,
        limit: u64,
    ) -> Result<SpeechIssuePage> {
        if !matches!(stage, "transcribe" | "align" | "annotate" | "punctuate")
            || !matches!(state, "review" | "failed")
            || !(1..=100).contains(&limit)
            || offset > i64::MAX as u64
        {
            return Err(Error::new(
                "ARGUMENT_INVALID",
                "请选择有效的语音处理阶段、状态和分页范围。",
            ));
        }
        let mut connection = self.connect(false)?;
        let db = connection.transaction()?;
        let project = Self::read(&db)?;
        let asset = crate::timeline::find_asset(&project.current.assets, asset_id)?;
        asset.track(stream)?;
        let origin = asset.media.start_us.unwrap_or(0);
        if !has_table(&db, "speech_chunks")? {
            return Ok(SpeechIssuePage {
                items: Vec::new(),
                total: 0,
                next_offset: None,
            });
        }
        let filter = format!(
            "FROM speech_chunks c WHERE asset=?1 AND stream=?2 AND status=?3 AND NOT ({})
            AND CASE cues WHEN '[]' THEN 'transcribe' WHEN 'null' THEN 'annotate'
                          WHEN ?4 THEN 'punctuate' ELSE 'align' END = ?5",
            super::ASR_BLOCKED
        );
        let total = db.query_row(
            &format!("SELECT COUNT(*) {filter}"),
            params![asset_id, stream as i64, state, punctuation::CUES, stage],
            |row| row.get::<_, i64>(0),
        )?;
        let mut query = db.prepare(&format!(
            "SELECT id,start_us,end_us,error {filter} ORDER BY start_us,id LIMIT ?6 OFFSET ?7"
        ))?;
        let mut items = query
            .query_map(
                params![
                    asset_id,
                    stream as i64,
                    state,
                    punctuation::CUES,
                    stage,
                    limit as i64,
                    offset as i64
                ],
                |row| {
                    Ok(SpeechIssue {
                        id: row.get(0)?,
                        start_us: row.get(1)?,
                        end_us: row.get(2)?,
                        reason: row.get(3)?,
                        targets: Vec::new(),
                    })
                },
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let targets = match stage {
            "align" if has_table(&db, "speech_cue_failures")? => Some(
                "SELECT f.cue,j.value AS data,f.reason FROM speech_chunks c, json_each(c.cues) j
                 JOIN speech_cue_failures f ON f.chunk=c.id AND f.cue=json_extract(j.value,'$.id')
                 WHERE c.id=?1",
            ),
            "transcribe" if has_table(&db, "speech_seam_checks")? => Some(
                "SELECT f.cue,f.candidate AS data,
                    CASE WHEN s.chunk IS NOT NULL THEN '局部复转写未能证实这里是重复或截断，已保留原文。' END AS reason
                 FROM speech_asr_conflicts f LEFT JOIN speech_seam_checks s
                    ON s.chunk=f.chunk AND s.cue=f.cue AND s.candidate=f.candidate
                 WHERE f.chunk=?1",
            ),
            "transcribe" if has_table(&db, "speech_asr_conflicts")? => Some(
                "SELECT cue,candidate AS data,NULL AS reason FROM speech_asr_conflicts WHERE chunk=?1",
            ),
            _ => None,
        };
        if let Some(targets) = targets {
            let mut document = None;
            let mut statement = db.prepare(&format!(
                "SELECT cue,json_extract(data,'$.text'),json_extract(data,'$.startUs')-?2,
                        json_extract(data,'$.endUs')-?2,reason
                 FROM ({targets}) ORDER BY 3,1"
            ))?;
            for item in &mut items {
                let rows = statement.query_map(params![item.id, origin], |row| {
                    let start: i64 = row.get(2)?;
                    let end: i64 = row.get(3)?;
                    let start_us = start.clamp(item.start_us, item.end_us);
                    let end_us = end.clamp(start_us, item.end_us);
                    Ok((
                        SpeechIssueTarget {
                            cue_id: row.get(0)?,
                            text: row.get(1)?,
                            current: None,
                            start_us,
                            end_us,
                            reason: row.get(4)?,
                        },
                        (start + origin)..(end + origin),
                    ))
                })?;
                for row in rows {
                    let (mut target, bounds) = row?;
                    if target.start_us >= target.end_us {
                        continue;
                    }
                    if stage == "transcribe" && asset.aligned_streams.contains(&stream) {
                        // The candidate can extend beyond the clipped listing interval.
                        let doc = match &document {
                            Some(doc) => doc,
                            None => {
                                document.insert(Self::read_track_document(&db, asset_id, stream)?)
                            }
                        };
                        let range = super::review::review_range(&doc.words, bounds, false);
                        target.current = super::review::review_text(&doc.words[range]);
                    }
                    item.targets.push(target);
                }
            }
        }
        let next = offset + items.len() as u64;
        Ok(SpeechIssuePage {
            items,
            total: total as u64,
            next_offset: (next < total as u64).then_some(next),
        })
    }
}

impl Store {
    pub fn speech_repair_start(&self, asset_id: &str, stream: usize) -> Result<usize> {
        let mut db = self.connect(false)?;
        super::initialize(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let project = Self::read(&tx)?;
        let asset = crate::timeline::find_asset(&project.current.assets, asset_id)?;
        asset.track(stream)?;
        let source = super::source_key(asset)?;
        let queued = tx.execute(
            "UPDATE speech_chunks SET status='queued', error=NULL
             WHERE asset=?1 AND stream=?2 AND source=?3 AND status='review'
               AND EXISTS(SELECT 1 FROM speech_cue_failures f WHERE f.chunk=speech_chunks.id
                   AND f.code='time_bounds' AND f.reason LIKE '第 1 个字的时间落在送入模型的音频之前%')",
            params![asset_id, stream as i64, source],
        )?;
        tx.commit()?;
        Ok(queued)
    }
}

impl Store {
    pub fn speech_apply_start_repairs(
        &self,
        asset_id: &str,
        stream: usize,
        repaired: &Store,
    ) -> Result<usize> {
        let repaired_asset = repaired.asset(asset_id)?;
        let repaired_source = super::source_key(&repaired_asset)?;
        let validated = repaired.track_document(asset_id, stream)?;
        let mut applied = 0;
        self.write_transaction(|state, tx| {
            let asset = crate::timeline::find_asset(&state.current.assets, asset_id)?.clone();
            if repaired_source != super::source_key(&asset)? {
                return Err(Error::new("SPEECH_STALE_SOURCE", "验证结果来自另一份音频。"));
            }
            let origin = asset.media.start_us.unwrap_or(0);
            let track = asset.track(stream)?;
            let start = track.start_us.unwrap_or(origin).max(origin);
            let media_end = origin.saturating_add(asset.media.duration_us.unwrap_or(i64::MAX - origin.max(0)));
            let end = track.duration_us.map_or(media_end, |duration| start.saturating_add(duration).min(media_end));
            let mut doc = Self::read_track_document(tx, asset_id, stream)?;
            let mut stmt = tx.prepare(
                "SELECT c.id,c.cues,f.cue FROM speech_cue_failures f JOIN speech_chunks c ON c.id=f.chunk
                 WHERE c.asset=?1 AND c.stream=?2 AND c.source=?3 AND c.status='review'
                   AND f.code='time_bounds' AND f.reason LIKE '第 1 个字的时间落在送入模型的音频之前%'
                 ORDER BY c.start_us,c.id"
            )?;
            let rows = stmt.query_map(params![asset_id, stream as i64, repaired_source], |r|
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            drop(stmt);
            let by_id: std::collections::HashMap<_, _> = validated.words.iter().enumerate()
                .map(|(index, word)| (word.id.as_str(), index)).collect();
            for (chunk, cues, id) in rows {
                let super::Cues(cues) = serde_json::from_str(&cues)?;
                let Some(queued) = cues.iter().find(|word| word.id == id) else { continue };
                let current = doc.words.partition_point(|word| word.start_us < queued.start_us);
                let Some(cue) = doc.words.get(current).filter(|word| word.id == id && !word.character_timed
                    && word.end_us == queued.end_us
                    && word.text.chars().filter(|&ch| !crate::speech::punctuation::is_mark(ch))
                        .eq(queued.text.chars().filter(|&ch| !crate::speech::punctuation::is_mark(ch)))).cloned()
                else { continue };
                let Some(&index) = by_id.get(id.as_str()) else { continue };
                let prefix = format!("{id}:speech:");
                let replacement: Vec<_> = validated.words[index..].iter().enumerate()
                    .take_while(|(index, word)| word.character_timed &&
                        (*index == 0 || word.id.starts_with(&prefix)))
                    .map(|(_, word)| word.clone()).collect();
                let bounds = super::cue_context(&cue, &doc.words, &(start..end));
                if replacement.is_empty()
                    || replacement.iter().map(|word| word.text.as_str()).collect::<String>() != cue.text
                    || replacement[0].start_us < bounds.start.max(cue.start_us.saturating_sub(super::ALIGNMENT_CONTEXT_US))
                    || replacement.last().unwrap().end_us > bounds.end.min(cue.end_us.saturating_add(super::ALIGNMENT_CONTEXT_US))
                    || !super::publish_refinement(state, tx, asset_id, stream, &mut doc, &cue, replacement)?
                {
                    continue;
                }
                tx.execute("DELETE FROM speech_cue_failures WHERE chunk=?1 AND cue=?2", params![chunk,id])?;
                tx.execute("UPDATE speech_chunks SET status='done',error=NULL WHERE id=?1
                    AND NOT EXISTS(SELECT 1 FROM speech_cue_failures WHERE chunk=?1)", [chunk])?;
                applied += 1;
            }
            if applied > 0 {
                let chunk = super::Chunk { id: 0, asset: asset_id.into(), stream, start: 0, end: 0,
                    source: repaired_source, cues: super::Cues(vec![]) };
                Self::save_speech_document(state, tx, &chunk, &doc)?;
            }
            Ok(applied > 0)
        })?;
        Ok(applied)
    }
}

#[derive(Serialize)]
pub struct ReviewRepair {
    alignment: usize,
    seams: usize,
    #[serde(skip_serializing_if = "is_zero")]
    queued: usize,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

impl Store {
    pub fn speech_repair_review(
        &self,
        id: &str,
        stream: usize,
        stage: Option<&str>,
    ) -> Result<ReviewRepair> {
        let mut db = self.connect(false)?;
        super::initialize(&db)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let state = Self::read(&tx)?;
        let asset = crate::timeline::find_asset(&state.current.assets, id)?;
        asset.track(stream)?;
        let source = super::source_key(asset)?;
        let args = params![id, stream as i64, source];
        if stage.is_some_and(|s| !matches!(s, "transcribe" | "align" | "punctuate" | "annotate")) {
            return Err(Error::new("ARGUMENT_INVALID", "未知的语音阶段。"));
        }
        let seams = if stage.is_none_or(|stage| stage == "transcribe") {
            let seams = tx.query_row(
                "SELECT count(*) FROM speech_asr_conflicts f JOIN speech_chunks c ON c.id=f.chunk
             WHERE c.asset=?1 AND c.stream=?2 AND c.source=?3 AND c.status='review'",
                args,
                |row| row.get::<_, i64>(0),
            )? as usize;
            tx.execute(
                "DELETE FROM speech_seam_checks WHERE chunk IN (SELECT id FROM speech_chunks
             WHERE asset=?1 AND stream=?2 AND source=?3 AND status='review' AND cues='[]')",
                args,
            )?;
            seams
        } else {
            0
        };
        let alignment = if stage.is_none_or(|stage| stage == "align") {
            tx.execute(
                &format!(
                    "UPDATE speech_chunks AS c SET status='queued',error=NULL
             WHERE asset=?1 AND stream=?2 AND source=?3 AND status='review' AND NOT ({})
               AND EXISTS(SELECT 1 FROM speech_cue_failures f WHERE f.chunk=c.id
                 AND f.code IN ('time_bounds','unit_mismatch','model_error'))",
                    super::ASR_BLOCKED
                ),
                args,
            )?
        } else {
            0
        };
        let queued = if let Some(stage) = stage {
            tx.execute(&format!("UPDATE speech_chunks AS c SET status='queued',error=NULL
              WHERE asset=?1 AND stream=?2 AND source=?3
                AND (status='failed' OR (?4='transcribe' AND cues='[]' AND status='review' AND error IS NOT NULL
                     AND NOT EXISTS(SELECT 1 FROM speech_asr_conflicts f WHERE f.chunk=c.id)))
                AND NOT ({})
              AND CASE cues WHEN '[]' THEN 'transcribe' WHEN '{{}}' THEN 'punctuate' WHEN 'null' THEN 'annotate' ELSE 'align' END=?4",
              super::ASR_BLOCKED), params![id,stream as i64,source,stage])?
        } else {
            0
        };
        tx.commit()?;
        Ok(ReviewRepair {
            alignment,
            seams,
            queued,
        })
    }
}
