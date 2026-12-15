//! Only inspect the candidate cuts near the requested position. No inference under a DB lock.
use super::*;
use crate::speech::segmentation::{self, PAD};
use std::path::Path;

#[expect(
    clippy::too_many_arguments,
    reason = "keep the database, detector and cancellation borrows explicit"
)]
pub(super) fn prepare(
    db: &Connection,
    cache: &Path,
    asset: &Asset,
    chunk: &mut Chunk,
    frozen: bool,
    profiles: &Profiles,
    detector: &mut Option<Worker>,
    cancel: impl Fn() -> bool + Copy,
) -> Result<(Range<u64>, Range<u64>)> {
    let (first, last) = track_bounds(asset, chunk.stream)?;
    let limit = profiles.transcribe.input_limit_us();
    if limit < 6_000_000 {
        return Err(Error::new("SPEECH_CONFIG", "转写窗口需要至少 6 秒。"));
    }
    let cap = limit - 2 * PAD;
    if frozen {
        if chunk.end - chunk.start > cap {
            return Err(Error::new(
                "SPEECH_CONFIG",
                "已有分段超过新模型的输入上限。",
            ));
        }
        return Ok((
            chunk.start..chunk.end,
            chunk.start.saturating_sub(PAD).max(first)..(chunk.end + PAD).min(last),
        ));
    }
    let (core, window) = probe(db, cache, asset, chunk, profiles, detector, cancel)?;
    freeze(db, chunk, &core, None)?;
    Ok((core, window))
}

// Detection is pure with respect to the queue. Only the owning coordinator
// may freeze a cut after rechecking the reservation.
pub(super) fn probe(
    db: &Connection,
    cache: &Path,
    asset: &Asset,
    chunk: &Chunk,
    profiles: &Profiles,
    detector: &mut Option<Worker>,
    cancel: impl Fn() -> bool + Copy,
) -> Result<(Range<u64>, Range<u64>)> {
    let (first, last) = track_bounds(asset, chunk.stream)?;
    let cap = profiles
        .transcribe
        .input_limit_us()
        .checked_sub(2 * PAD)
        .ok_or_else(|| Error::new("SPEECH_CONFIG", "转写窗口过短。"))?;
    crate::perf::timeline::purpose("vad");
    let focus = db
        .query_row(
            "SELECT at_us FROM speech_focus WHERE asset=?1 AND stream=?2",
            params![chunk.asset, chunk.stream as i64],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .map_or(chunk.start, |n| n.max(0) as u64);
    let core = segmentation::plan(chunk.start..chunk.end, focus, cap, |search, target| {
        let (from, to) = detector_bounds(search.clone(), first, last);
        let proxy = speech_audio(cache, asset, chunk.stream, from..to, cancel)?;
        let allowed = search.start - from..search.end - from;
        let preferred = target
            .saturating_sub(from)
            .clamp(allowed.start, allowed.end);
        if let Some(profile) = &profiles.vad {
            let spans = instance(detector, profile)?.detect(proxy.path(), cancel)?;
            let mut gaps = Vec::new();
            let mut prev = 0;
            for s in spans {
                let a = s.start_ms.saturating_mul(1000);
                let b = s.end_ms.saturating_mul(1000);
                if a < prev || a >= b || b > to - from + 1000 {
                    return Err(Error::new(
                        "SPEECH_MODEL",
                        "语音检测返回了越界或交叠的时间。",
                    ));
                }
                gaps.push(prev..a);
                prev = b;
            }
            if prev != 0 {
                gaps.push(prev..to - from);
                if let Some(p) = segmentation::pause(gaps.into_iter(), allowed.clone(), preferred) {
                    return Ok(from + p);
                }
            }
        }
        let _elapsed = timing::stage(timing::Stage::Vad);
        weak_boundary(proxy.path(), allowed, preferred).map(|p| from + p)
    })?;
    crate::perf::timeline::purpose("asr");
    Ok((
        core.clone(),
        core.start.saturating_sub(PAD).max(first)..(core.end + PAD).min(last),
    ))
}
pub(super) fn freeze(
    db: &Connection,
    chunk: &mut Chunk,
    core: &Range<u64>,
    advance: Option<(&Chunk, &read_ahead::Next)>,
) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let status = if let Some((previous, expected)) = advance {
        if read_ahead::next(&tx, previous)?.as_ref() != Some(expected) {
            return Err(Error::new("SPEECH_CANCELLED", "提前规划已失效。"));
        }
        "queued"
    } else {
        "running"
    };
    let changed=tx.execute("UPDATE speech_chunks SET start_us=?2,end_us=?3 WHERE id=?1 AND status=?7 AND source=?4 AND start_us=?5 AND end_us=?6 AND EXISTS(SELECT 1 FROM speech_asr_windows WHERE chunk=?1 AND version=2)",
        params![chunk.id,core.start as i64,core.end as i64,chunk.source,chunk.start as i64,chunk.end as i64,status])?;
    if changed != 1 {
        return Err(Error::new("SPEECH_CANCELLED", "转写任务已变更。"));
    }
    tx.execute(
        "UPDATE speech_asr_windows SET version=3 WHERE chunk=?1",
        [chunk.id],
    )?;
    for remainder in [chunk.start..core.start, core.end..chunk.end] {
        if remainder.is_empty() {
            continue;
        }
        let id:i64=tx.query_row("INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues) VALUES(?1,?2,?3,?4,?5,'[]') RETURNING id",
            params![chunk.asset,chunk.stream as i64,remainder.start as i64,remainder.end as i64,chunk.source],|r|r.get(0))?;
        tx.execute("INSERT INTO speech_asr_windows VALUES(?1,2)", [id])?;
    }
    tx.commit()?;
    chunk.start = core.start;
    chunk.end = core.end;
    Ok(())
}

fn weak_boundary(path: &Path, allowed: Range<u64>, target: u64) -> Result<u64> {
    let bytes = std::fs::read(path).map_err(|e| Error::new("SPEECH_IO", e.to_string()))?;
    let power = bytes[44..]
        .as_chunks::<640>()
        .0
        .iter()
        .map(|frame| {
            frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| {
                    let x = i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0;
                    x * x
                })
                .sum::<f64>()
                / 320.0
        })
        .collect::<Vec<_>>();
    let threshold = (power.iter().copied().fold(0., f64::max) * 0.04).min(0.012 * 0.012);
    let mut start = None;
    let mut gaps = Vec::new();
    for (i, x) in power.iter().copied().chain([f64::MAX]).enumerate() {
        let at = i as u64 * seams::FRAME_US;
        if x <= threshold {
            start.get_or_insert(at);
        } else if let Some(a) = start.take() {
            gaps.push(a..at);
        }
    }
    if let Some(at) = segmentation::pause(gaps.into_iter(), allowed.clone(), target) {
        return Ok(at);
    }
    Ok(power
        .windows(3)
        .enumerate()
        .filter_map(|(i, w)| {
            let at = (i as u64 + 1) * seams::FRAME_US;
            allowed.contains(&at).then_some((w.iter().sum::<f64>(), at))
        })
        .min_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1.abs_diff(target).cmp(&b.1.abs_diff(target)))
        })
        .map_or(target, |p| p.1))
}

pub(super) fn track_bounds(asset: &Asset, stream: usize) -> Result<(u64, u64)> {
    let origin = asset.media.start_us.unwrap_or(0);
    let track = asset.track(stream)?;
    let first = track
        .start_us
        .unwrap_or(origin)
        .saturating_sub(origin)
        .max(0) as u64;
    let end = asset
        .media
        .duration_us
        .or(track.duration_us)
        .unwrap_or(0)
        .max(0) as u64;
    let last = track
        .duration_us
        .map_or(end, |n| end.min(first.saturating_add(n.max(0) as u64)));
    Ok((first, last))
}

pub(super) fn detector_bounds(search: Range<u64>, first: u64, last: u64) -> (u64, u64) {
    (
        search.start.saturating_sub(1_000_000).max(first),
        search.end.saturating_add(1_000_000).min(last),
    )
}
