//! Pick a bounded source interval. Never discard silence or short utterances.
use std::ops::Range;
pub const PAD: u64 = 1_500_000;
pub const MAX_INPUT: u64 = 28_000_000;

pub fn plan<E>(
    pending: Range<u64>,
    focus: u64,
    cap: u64,
    mut cut: impl FnMut(Range<u64>, u64) -> Result<u64, E>,
) -> Result<Range<u64>, E> {
    let (a, b) = (pending.start, pending.end);
    if b - a <= cap {
        return Ok(pending);
    }
    let f = focus.clamp(a, b);
    let min = cap / 4;
    let target = cap * 3 / 4;
    // Work backwards when the playhead is near the end.
    if b - f <= cap / 2 {
        let lo = b - cap;
        let hi = b - cap / 2;
        let left = cut(lo.max(a + min)..hi, b - target)?;
        return Ok(left..b);
    }
    let left = if f - a < cap / 2 {
        a
    } else {
        cut((f - cap / 2).max(a + min)..f - cap / 8, f - cap / 3)?
    };
    let right = if b - left <= cap {
        b
    } else {
        // If two windows suffice, avoid leaving an unnecessary third fragment.
        let earliest = if b - left <= cap + target {
            (b - cap).max(left + cap / 2)
        } else {
            left + cap / 2
        };
        cut(earliest..(left + cap).min(b - min), left + target)?
    };
    Ok(left..right)
}

// Durations and timestamps are relative to the detector input, in microseconds.
pub fn pause(
    gaps: impl Iterator<Item = Range<u64>>,
    allowed: Range<u64>,
    target: u64,
) -> Option<u64> {
    gaps.filter_map(|gap| {
        let len = gap.end.checked_sub(gap.start)?;
        if len < 150_000 {
            return None;
        }
        let lo = allowed.start.max(gap.start + 60_000);
        let hi = allowed.end.min(gap.end - 60_000);
        if lo > hi {
            return None;
        }
        let point = if len > 1_000_000 {
            target.clamp(lo, hi)
        } else {
            (gap.start + len / 2).clamp(lo, hi)
        };
        Some((len < 300_000, point.abs_diff(target), point))
    })
    .min()
    .map(|v| v.2)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn covers_focus_and_leaves_no_tiny_fragments() {
        for n in 26..160 {
            for f in 0..=n {
                for right in [false, true] {
                    let r = plan(0..n * 1_000_000, f * 1_000_000, 25_000_000, |s, _| {
                        Ok::<_, ()>(if right { s.end } else { s.start })
                    })
                    .unwrap();
                    assert!(
                        r.start <= f * 1_000_000
                            && r.end >= f * 1_000_000
                            && r.end - r.start <= 25_000_000
                    );
                    assert!(r.start == 0 || r.start >= 6_250_000);
                    assert!(r.end == n * 1_000_000 || n * 1_000_000 - r.end >= 6_250_000);
                }
            }
        }
    }
    #[test]
    fn prefers_real_pause_over_nearby_breath() {
        assert_eq!(
            pause(
                [100_000..280_000, 1_000_000..1_400_000].into_iter(),
                0..2_000_000,
                190_000
            ),
            Some(1_200_000)
        );
    }
}
