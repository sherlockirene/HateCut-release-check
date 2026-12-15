//! Source-clock decisions that are independent of the recognizer.
use std::ops::Range;

pub(crate) const PROBE_US: u64 = 1_000_000;
pub(crate) const FRAME_US: u64 = 20_000;
const OVERLAP_US: u64 = 600_000;
const QUIET_FRAMES: usize = 6;

pub(crate) struct Boundary {
    pub at_us: u64,
    pub context_us: u64,
}

pub(crate) fn boundary(nominal: u64, rms: &[f32]) -> Boundary {
    let middle = rms.len() / 2;
    let peak = rms.iter().copied().fold(0.0_f32, f32::max);
    let threshold = (peak * 0.20).min(0.012);
    let mut from = 0;
    let mut best: Option<usize> = None;
    while from < rms.len() {
        if rms[from] > threshold {
            from += 1;
            continue;
        }
        let to = from
            + rms[from..]
                .iter()
                .take_while(|&&value| value <= threshold)
                .count();
        if to - from >= QUIET_FRAMES {
            let cut = (from + to) / 2;
            if best.is_none_or(|old| cut.abs_diff(middle) < old.abs_diff(middle)) {
                best = Some(cut);
            }
        }
        from = to;
    }
    match best {
        Some(cut) => Boundary {
            at_us: nominal.saturating_sub(PROBE_US) + cut as u64 * FRAME_US,
            context_us: 0,
        },
        None => Boundary {
            at_us: nominal,
            context_us: OVERLAP_US,
        },
    }
}

pub(crate) fn owns(core: Range<i64>, start: i64, end: i64) -> bool {
    core.contains(&start.saturating_add(end.saturating_sub(start) / 2))
}

pub(crate) fn same_occurrence(text: &str, a: Range<i64>, other: &str, b: Range<i64>) -> bool {
    let overlap = a.end.min(b.end).saturating_sub(a.start.max(b.start));
    if overlap <= 0 || overlap.saturating_mul(2) < (a.end - a.start).max(b.end - b.start) {
        return false;
    }
    let mut left = text.chars().filter(|c| c.is_alphanumeric());
    let mut right = other.chars().filter(|c| c.is_alphanumeric());
    left.next().zip(right.next()).is_some_and(|(first, other)| {
        first.eq_ignore_ascii_case(&other)
            && left
                .map(|c| c.to_ascii_lowercase())
                .eq(right.map(|c| c.to_ascii_lowercase()))
    })
}

pub(crate) fn corroborates_truncation(
    published: (&str, Range<i64>),
    candidate: (&str, Range<i64>),
    observed: (&str, Range<i64>),
) -> bool {
    let (text, range) = published;
    let (other, candidate) = candidate;
    let (confirmed, confirmed_range) = observed;
    let tolerance = 180_000;
    if range.start.abs_diff(confirmed_range.start) > tolerance
        || range.end.abs_diff(confirmed_range.end) > tolerance
        || !same_occurrence(text, range.clone(), confirmed, confirmed_range)
        || candidate.start < range.start.saturating_sub_unsigned(tolerance)
        || candidate.end > range.end.saturating_add_unsigned(tolerance)
        || candidate.end <= range.start
        || candidate.start >= range.end
    {
        return false;
    }
    let spoken = |text: &str| {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect::<String>()
    };
    let published = spoken(text);
    let candidate_text = spoken(other);
    candidate_text.chars().count() >= 2
        && (published.starts_with(&candidate_text)
            && range.start.abs_diff(candidate.start) <= tolerance
            || published.ends_with(&candidate_text)
                && range.end.abs_diff(candidate.end) <= tolerance)
}

#[cfg(test)]
mod corroboration_tests {
    use super::*;

    #[test]
    fn confirms_truncated_edges_but_keeps_different_words_and_other_occurrences() {
        let published = ("后来我们一起回去了。", 1_000_000..2_000_000);
        assert!(corroborates_truncation(
            published.clone(),
            ("我们一起回去了。", 1_200_000..2_000_000),
            ("后来我们一起回去了", 980_000..2_030_000)
        ));
        assert!(!corroborates_truncation(
            published.clone(),
            ("后来我们没回去。", 1_050_000..2_000_000),
            ("后来我们一起回去了", 980_000..2_030_000)
        ));
        assert!(!corroborates_truncation(
            published.clone(),
            ("我们一起回去了。", 2_100_000..2_600_000),
            ("后来我们一起回去了", 980_000..2_030_000)
        ));
        assert!(!corroborates_truncation(
            published,
            ("我们一起回去了。", 1_200_000..2_000_000),
            ("后来我们一起回去了", 1_500_000..2_400_000)
        ));
    }
}

pub(crate) fn spoken_text(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub(crate) fn omitted_edge(published: &str, candidate: &str, trailing: bool) -> Option<String> {
    let published = spoken_text(published);
    let candidate = spoken_text(candidate);
    if published.is_empty() {
        return None;
    }
    let extra = if trailing {
        candidate.strip_prefix(&published)
    } else {
        candidate.strip_suffix(&published)
    }?;
    (extra.chars().count() >= 2).then(|| extra.to_owned())
}

#[cfg(test)]
mod omission_tests {
    use super::*;
    fn corroborates_omission(
        published: &str,
        candidate: &str,
        observed: &str,
        trailing: bool,
    ) -> bool {
        omitted_edge(published, candidate, trailing).as_deref() == Some(&spoken_text(observed))
    }

    #[test]
    fn omission_requires_exact_corroboration_on_the_uncovered_side() {
        assert!(corroborates_omission(
            "我们一起",
            "我们一起回去了",
            "回去了",
            true
        ));
        assert!(corroborates_omission(
            "回去了",
            "我们一起回去了",
            "我们一起",
            false
        ));
        assert!(!corroborates_omission(
            "我们不要",
            "我们一起回去了",
            "回去了",
            true
        ));
        assert!(!corroborates_omission(
            "我们一起",
            "我们一起回去了",
            "一起回去了",
            true
        ));
        assert!(!corroborates_omission("回去", "回去啊", "啊", true));
    }
}

// Verify the entire join, including the character already published by the previous window.
pub(crate) fn continuation<'a>(
    left: &str,
    word: &str,
    candidate: &'a str,
    heard: &str,
    end_delta_us: u64,
) -> Option<&'a str> {
    let first = spoken_text(word);
    if end_delta_us > 180_000
        || first.chars().count() != 1
        || !candidate.chars().all(|c| matches!(c, '㐀'..='鿿'))
    {
        return None;
    }
    let extra = candidate.strip_prefix(&first).unwrap_or(candidate);
    let joined = format!("{first}{extra}");
    let heard = spoken_text(heard);
    let prefix = heard.strip_suffix(&joined)?;
    if extra.is_empty() || heard.find(&joined)? != prefix.len() {
        return None;
    }
    if !prefix.is_empty() {
        let left = spoken_text(left);
        let mut anchor = left.chars().rev();
        let mut actual = prefix.chars().rev();
        for _ in 0..2 {
            if anchor.next()? != actual.next()? {
                return None;
            }
        }
    }
    Some(extra)
}

#[cfg(test)]
mod continuation_tests {
    use super::*;
    #[test]
    fn validates_the_join_in_context_and_preserves_repetitions() {
        let join = |left, word, candidate, heard| continuation(left, word, candidate, heard, 0);
        assert_eq!(
            join(
                "试图",
                "生",
                "生过那个炉子从未生",
                "小时候试图生过那个炉子从未生"
            ),
            Some("过那个炉子从未生")
        );
        assert_eq!(join("沿着", "铁。", "路", "铁路"), Some("路"));
        assert_eq!(join("沿着", "铁。", "路", "沿着铁路"), Some("路"));
        assert_eq!(join("沿着", "铁。", "路", "沿着公路"), None);
        assert_eq!(join("试图", "生", "生过", "试图生生过"), None);
        assert_eq!(join("他", "我", "我", "我"), None);
        assert_eq!(join("沿着", "铁。", "路", "铁路铁路"), None);
        assert_eq!(continuation("沿着", "铁", "路", "铁路", 500_000), None);
    }
}
