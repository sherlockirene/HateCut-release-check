//! Ordered speech lane: warm one already queued ASR interval during model work.
//! Protect initial ASR; start with its first post-processing opportunity.
//! No model, editing state, token, playback plan or retained audio travels here.
use super::*;
use crate::{
    pcm_cache::{StreamingPcm, urgent},
    speech::segmentation::{self, PAD},
};
use rusqlite::OpenFlags;
use std::{
    cell::Cell,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Next {
    pub(super) id: i64,
    pub(super) span: Range<u64>,
    focus: Option<u64>,
    pub(super) generation: i64,
}

impl Next {
    // A forward split yields exactly one remainder. Interior cuts (e.g.
    // focused editing), queued manual work and backwards windows are not
    // guesses we can safely turn into a second exact input.
    pub(super) fn suffix(&self, cut: &Range<u64>) -> Option<Self> {
        if self.id <= 0
            || self.focus.is_some_and(|f| f > self.span.start)
            || cut.start != self.span.start
            || cut.is_empty()
            || cut.end >= self.span.end
        {
            return None;
        }
        Some(Self {
            id: -self.id,
            span: cut.end..self.span.end,
            ..self.clone()
        })
    }
    pub(super) fn matches_row(&self, actual: &Self) -> bool {
        actual.id > 0
            && self.span == actual.span
            && self.focus == actual.focus
            && self.generation == actual.generation
    }
    pub(super) fn is_current(
        &self,
        db: &Connection,
        from: &Chunk,
        precursor: Option<&Self>,
    ) -> Result<bool> {
        Ok(required(db, from)?.is_some_and(|row| match precursor {
            None => self == &row,
            Some(parent) => parent == &row || self.matches_row(&row),
        }))
    }
}

pub(super) fn next(db: &Connection, current: &Chunk) -> Result<Option<Next>> {
    select(db, current, false)
}

// A playback lease controls admission, not the identity of a window. Only
// the single required input may be retained while a lease is active. The
// optional warmer and the transaction that freezes a cut still respect it.
pub(super) fn required(db: &Connection, current: &Chunk) -> Result<Option<Next>> {
    select(db, current, true)
}
fn select(db: &Connection, current: &Chunk, retain: bool) -> Result<Option<Next>> {
    Ok(db
        .query_row(
            "SELECT c.id,c.start_us,c.end_us,f.at_us,
           COALESCE((SELECT value FROM speech_generation WHERE id=1),0)
         FROM speech_chunks c JOIN speech_asr_windows w ON w.chunk=c.id AND w.version=2
         LEFT JOIN speech_focus f ON f.id=1
         WHERE c.asset=?1 AND c.stream=?2 AND c.source=?3 AND c.cues='[]' AND c.status='queued'
           AND (f.id IS NULL OR (f.asset=c.asset AND f.stream=c.stream))
           AND EXISTS (SELECT 1 FROM speech_chunks WHERE id=?4 AND status IN ('running','done','queued'))
           AND NOT EXISTS (SELECT 1 FROM speech_pauses WHERE asset=?1 AND stream=?2)
           AND (?6 OR NOT EXISTS (SELECT 1 FROM speech_playback_budget WHERE busy_until_ms>?5))
           AND NOT EXISTS (SELECT 1 FROM speech_priority p JOIN speech_chunks t ON p.chunk=t.id
                           WHERE t.status='queued' AND p.priority=2)
         ORDER BY CASE WHEN f.id IS NULL THEN 0 ELSE MAX(c.start_us-f.at_us,f.at_us-c.end_us,0) END,
                  c.start_us,c.id LIMIT 1",
            params![
                current.asset,
                current.stream as i64,
                current.source,
                current.id,
                unix_ms(),retain
            ],
            |r| {
                Ok(Next {
                    id: r.get(0)?,
                    span: r.get::<_, i64>(1)?.max(0) as u64..r.get::<_, i64>(2)?.max(0) as u64,
                    focus: r.get::<_, Option<i64>>(3)?.map(|n| n.max(0) as u64),
                    generation: r.get(4)?,
                })
            },
        )
        .optional()?)
}

pub(super) fn window(next: &Next, first: u64, last: u64, limit: u64) -> Option<Range<u64>> {
    let span = &next.span;
    if span.is_empty()
        || span.start < first
        || span.end > last
        || !(6_000_000..=segmentation::MAX_INPUT).contains(&limit)
    {
        return None;
    }
    let cap = limit - 2 * PAD;
    let focus = next.focus.unwrap_or(span.start).clamp(span.start, span.end);
    // Stop at the first real detector query. Do not predict its answer.
    // At the leading/trailing edge, the adjacent part up to the search is
    // also guaranteed ASR input whatever cut the detector ultimately chooses.
    let start = span.start.saturating_sub(PAD).max(first);
    let end = span.end.saturating_add(PAD).min(last);
    Some(
        match segmentation::plan(span.clone(), focus, cap, |search, _| Err(search)) {
            Ok(_) => start..end,
            Err(search) => {
                let (lo, hi) = planning::detector_bounds(search, first, last);
                if span.end - focus <= cap / 2 {
                    lo..end
                } else if focus - span.start < cap / 2 {
                    start..hi
                } else {
                    lo..hi
                }
            }
        },
    )
}

fn warm(
    project: &Path,
    cache: &Path,
    asset: &Asset,
    current: &Chunk,
    limit: u64,
    finished: &AtomicBool,
) -> Result<()> {
    let db = Connection::open_with_flags(project, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::ZERO)?;
    let Some(demand) = next(&db, current)? else {
        return Ok(());
    };
    let (first, last) = planning::track_bounds(asset, current.stream)?;
    let Some(interval) = window(&demand, first, last, limit) else {
        return Ok(());
    };
    if finished.load(Ordering::Acquire) || urgent(cache) || source_key(asset)? != current.source {
        return Ok(());
    }
    let _target =
        crate::perf::timeline::task(demand.id, current.stream, interval.clone(), "lookahead");
    let pcm = StreamingPcm::preview_next(cache, asset, current.stream)?;
    if !pcm.is_indexed() || source_key(asset)? != current.source {
        return Ok(());
    }
    let check = Cell::new(Instant::now());
    let start = wave::to_frame(interval.start);
    let frames = wave::to_frame(interval.end).saturating_sub(start);
    pcm.warm_speech(start, start + frames / 3 * 3, || {
        if finished.load(Ordering::Acquire) {
            return true;
        }
        let now = Instant::now();
        if now < check.get() {
            return false;
        }
        check.set(now + Duration::from_millis(35));
        !matches!(next(&db,current),Ok(Some(fresh)) if fresh==demand)
    })
}

pub(super) fn overlap<T>(
    project: &Path,
    cache: &Path,
    asset: &Asset,
    current: &Chunk,
    limit: u64,
    run: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let trial = crate::perf::scope::current();
    if trial.as_ref().is_some_and(|t| !t.prefetch) || urgent(cache) {
        return run();
    }
    let clock = timing::capture();
    let finished = AtomicBool::new(false);
    thread::scope(|scope| {
        let task = thread::Builder::new()
            .name("pcm-next-asr".into())
            .spawn_scoped(scope, || {
                let _clock = timing::attach(clock);
                let _scope = trial.map(|trial| crate::perf::scope::enter(trial, true));
                // Read-ahead is optional. An error, stale source or busy DB always
                // leaves the original synchronous request in charge of recovery.
                let _ = warm(project, cache, asset, current, limit, &finished);
            });
        let result = run();
        finished.store(true, Ordering::Release);
        if let Ok(task) = task {
            let _ = task.join();
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcm_cache::{PlaybackPressure, ready_ranges};
    use std::{fs::File, process::Command};

    #[test]
    fn warmup_tracks_the_first_real_cut_without_guessing_a_boundary() {
        let query = |focus| {
            window(
                &Next {
                    id: 1,
                    span: 20_000_000..80_000_000,
                    focus: Some(focus),
                    generation: 0,
                },
                0,
                80_000_000,
                28_000_000,
            )
            .unwrap()
        };
        assert_eq!(query(0), 18_500_000..46_000_000);
        assert_eq!(query(80_000_000), 54_000_000..80_000_000);
        assert_eq!(query(50_000_000), 36_500_000..47_875_000);
        let tail = Next {
            id: 2,
            span: 76_000_000..80_000_000,
            focus: None,
            generation: 0,
        };
        assert_eq!(
            window(&tail, 0, 80_000_000, 28_000_000),
            Some(74_500_000..80_000_000)
        );
    }

    #[test]
    fn only_queued_unpaused_current_audio_is_warmed_and_no_lock_crosses_model_idle() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("project");
        let db = Connection::open(&db_path).unwrap();
        initialize(&db).unwrap();
        let file = tmp.path().join("fixture.wav");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=r=48000:d=80"
                ])
                .arg(&file)
                .status()
                .unwrap()
                .success()
        );
        let asset = Asset {
            id: "a".into(),
            media: crate::media::probe(&file).unwrap(),
            path: file,
            alignment_status: AlignmentStatus::Pending,
            aligned_streams: vec![],
        };
        let current = Chunk {
            id: 1,
            asset: "a".into(),
            stream: 0,
            start: 0,
            end: 20_000_000,
            source: source_key(&asset).unwrap(),
            cues: Cues(vec![]),
        };
        db.execute("INSERT INTO speech_chunks(id,asset,stream,start_us,end_us,source,cues,status)
            VALUES(1,'a',0,0,20000000,?1,'[]','running'),(2,'a',0,20000000,80000000,?1,'[]','queued')",[&current.source]).unwrap();
        db.execute("INSERT INTO speech_asr_windows VALUES (2,2)", [])
            .unwrap();
        let cache = tmp.path().join("cache");
        let active = AtomicBool::new(false);
        let prepare = || warm(&db_path, &cache, &asset, &current, 28_000_000, &active).unwrap();
        let first = next(&db, &current).unwrap().unwrap();
        db.execute("INSERT INTO speech_generation VALUES(1,1)", [])
            .unwrap();
        assert_ne!(next(&db, &current).unwrap().unwrap(), first);
        let mut queued = Chunk {
            id: 2,
            start: 20_000_000,
            end: 80_000_000,
            ..current.clone()
        };
        assert!(
            planning::freeze(
                &db,
                &mut queued,
                &(20_000_000..40_000_000),
                Some((&current, &first))
            )
            .is_err()
        );
        assert_eq!(
            next(&db, &current).unwrap().unwrap().span,
            20_000_000..80_000_000
        );
        db.execute("INSERT INTO speech_pauses VALUES('a',0)", [])
            .unwrap();
        prepare();
        assert!(!cache.exists());
        db.execute("DELETE FROM speech_pauses", []).unwrap();
        db.execute("INSERT INTO speech_focus VALUES(1,'a',1,0)", [])
            .unwrap();
        assert!(next(&db, &current).unwrap().is_none());
        db.execute("DELETE FROM speech_focus", []).unwrap();
        let player = PlaybackPressure::preparing(&cache);
        let later = PlaybackPressure::preparing(&cache);
        player.set(false);
        prepare();
        assert!(!cache.exists());
        drop(later);
        assert!(!urgent(&cache));
        active.store(true, Ordering::Release);
        prepare();
        assert!(!cache.exists());
        active.store(false, Ordering::Release);
        let held = PlaybackPressure::preparing(tmp.path());
        overlap(&db_path, &cache, &asset, &current, 28_000_000, || {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                if let Ok(guard) = File::open(cache.join("guard"))
                    && guard.try_lock().is_ok()
                    && let Ok(ready) = ready_ranges(&cache, &asset, 0)
                    && !ready.is_empty()
                {
                    assert_eq!(
                        ready,
                        vec![wave::Range {
                            start: 16 * wave::RATE,
                            end: 40 * wave::RATE
                        }]
                    );
                    break;
                }
                assert!(
                    Instant::now() < until,
                    "expected one 6-block batch and an idle writer"
                );
                thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        })
        .unwrap();
        drop(held);
        db.execute("UPDATE speech_chunks SET status='cancelled' WHERE id=1", [])
            .unwrap();
        assert!(next(&db, &current).unwrap().is_none());
    }
}

#[cfg(test)]
mod forecast_tests {
    use super::*;
    #[test]
    fn project_only_a_forward_remainder_and_require_the_same_range_focus_and_generation() {
        let next = Next {
            id: 7,
            span: 10..90,
            focus: Some(0),
            generation: 3,
        };
        let draft = next.suffix(&(10..30)).unwrap();
        assert_eq!(draft.id, -7);
        let actual = Next {
            id: 19,
            span: 30..90,
            ..next.clone()
        };
        assert!(draft.matches_row(&actual));
        assert!(!draft.matches_row(&Next {
            id: -7,
            ..actual.clone()
        }));
        assert!(!draft.matches_row(&Next {
            span: 31..90,
            ..actual.clone()
        }));
        assert!(!draft.matches_row(&Next {
            focus: Some(12),
            ..actual.clone()
        }));
        assert!(!draft.matches_row(&Next {
            generation: 4,
            ..actual
        }));
        for core in [10..90, 20..40, 30..90, 10..10, 10..91] {
            assert!(next.suffix(&core).is_none());
        }
        assert!(draft.suffix(&(30..50)).is_none());
        assert!(
            Next {
                focus: Some(20),
                ..next
            }
            .suffix(&(10..30))
            .is_none()
        );
    }
}
