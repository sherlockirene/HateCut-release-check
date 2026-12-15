//! Source-time alignment rules. This module never opens audio, starts workers,
//! retries requests or publishes changes. Those decisions belong to the queue.
use super::{ALIGNMENT_CONTEXT_US, ASR_TIMING_MARGIN_US, JOINT_ALIGNMENT_MAX_US};
use crate::{media::Word, speech::Item};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

// An intervening punctuation edit does not invalidate the requested cue.
pub(super) fn pending(requested: &[Word], words: &[Word], resolved: &HashSet<String>) -> Vec<Word> {
    requested
        .iter()
        .filter(|cue| !resolved.contains(&cue.id))
        .filter_map(|cue| {
            let index = words.partition_point(|word| word.start_us < cue.start_us);
            words
                .get(index)
                .filter(|word| {
                    !word.character_timed
                        && word.id == cue.id
                        && word.end_us == cue.end_us
                        && word
                            .text
                            .chars()
                            .filter(|&ch| !crate::speech::punctuation::is_mark(ch))
                            .eq(cue
                                .text
                                .chars()
                                .filter(|&ch| !crate::speech::punctuation::is_mark(ch)))
                })
                .cloned()
        })
        .collect()
}

pub(super) enum CueIssue {
    UnsupportedText,
    UnitMismatch,
    OutsideWindow {
        edge: &'static str,
        time: i64,
        limit: i64,
    },
    BeforeInput(usize),
    TimeBounds(String),
}
impl CueIssue {
    pub(super) fn detail(&self, origin: i64) -> (&'static str, String) {
        match self {
            Self::UnsupportedText => (
                "unsupported_text",
                "当前对齐模型不支持这句里的文字。".into(),
            ),
            Self::UnitMismatch => ("unit_mismatch", "模型返回的字数或字序与字幕不一致。".into()),
            Self::OutsideWindow { edge, time, limit } => (
                "time_bounds",
                format!(
                    "字级结果的{edge}为 {:.3} 秒，超出允许边界 {:.3} 秒，共 {} 毫秒。",
                    (time.saturating_sub(origin)) as f64 / 1_000_000.0,
                    (limit.saturating_sub(origin)) as f64 / 1_000_000.0,
                    time.abs_diff(*limit) as f64 / 1000.0,
                ),
            ),
            Self::BeforeInput(index) => (
                "time_bounds",
                format!("第 {index} 个字的时间落在送入模型的音频之前，目前保留句级时间。"),
            ),
            Self::TimeBounds(reason) => ("time_bounds", reason.clone()),
        }
    }
}

pub(super) fn cue_context(cue: &Word, words: &[Word], source: &Range<i64>) -> Range<i64> {
    let index = words.partition_point(|word| word.start_us < cue.start_us);
    let start = index.checked_sub(1).map_or(source.start, |previous| {
        words[previous].end_us.max(source.start)
    });
    let end = words
        .get(index + 1)
        .map_or(source.end, |next| next.start_us.min(source.end));
    start..end
}

pub(super) type Refinement = (Word, Vec<Word>);

pub(super) fn joined_neighbors<'a>(
    cue: &Word,
    issue: &CueIssue,
    words: &'a [Word],
) -> Option<[&'a Word; 2]> {
    let index = words.partition_point(|word| word.start_us < cue.start_us);
    let pair = match issue {
        CueIssue::OutsideWindow { edge: "结尾", .. } => {
            [words.get(index)?, words.get(index + 1)?]
        }
        CueIssue::OutsideWindow { edge: "开头", .. } => {
            [words.get(index.checked_sub(1)?)?, words.get(index)?]
        }
        _ => return None,
    };
    let [left, right] = pair;
    if left.character_timed
        || right.character_timed
        || right.start_us.saturating_sub(left.end_us) > ALIGNMENT_CONTEXT_US
        || right.end_us.saturating_sub(left.start_us) > JOINT_ALIGNMENT_MAX_US
    {
        return None;
    }
    Some(pair)
}

pub(super) fn units(value: &str) -> Option<Vec<char>> {
    let mut letters = Vec::new();
    for char in value.chars() {
        if matches!(char, '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{2ffff}') {
            letters.push(char);
        } else if char.is_alphanumeric() {
            return None;
        }
    }
    (!letters.is_empty()).then_some(letters)
}

pub(super) fn pieces(value: &str) -> Vec<String> {
    let mut text = String::new();
    let mut pieces: Vec<String> = Vec::new();
    for char in value.chars() {
        if matches!(char, '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{2ffff}') {
            text.push(char);
            pieces.push(std::mem::take(&mut text));
        } else if let Some(piece) = pieces.last_mut() {
            piece.push(char);
        } else {
            text.push(char);
        }
    }
    pieces
}

pub(super) fn refine_cue(
    cue: &Word,
    items: &[Item],
    origin: i64,
    first_allowed: i64,
    last_allowed: i64,
) -> std::result::Result<Vec<Word>, CueIssue> {
    let expected = units(&cue.text).ok_or(CueIssue::UnsupportedText)?;
    if expected.len() != items.len()
        || expected.iter().zip(items).any(|(expected, item)| {
            let mut chars = item.text.chars();
            chars.next() != Some(*expected) || chars.next().is_some()
        })
    {
        return Err(CueIssue::UnitMismatch);
    }
    let pieces = pieces(&cue.text);
    let mut previous = None;
    let mut result = Vec::with_capacity(items.len());
    for (index, (item, text)) in items.iter().zip(pieces).enumerate() {
        if item.start_ms < 0 || item.end_ms < 0 {
            return Err(CueIssue::BeforeInput(index + 1));
        }
        let time = |ms: i64| {
            ms.checked_mul(1000)
                .and_then(|us| origin.checked_add(us))
                .ok_or_else(|| CueIssue::TimeBounds("模型返回了无法读取的字级时间。".into()))
        };
        let first = time(item.start_ms)?;
        let last = time(item.end_ms)?;
        if last <= first || previous.is_some_and(|end| first < end) {
            return Err(CueIssue::TimeBounds(format!(
                "第 {} 个字的时长无效，或与前一个字的时间重叠。",
                index + 1
            )));
        }
        previous = Some(last);
        result.push(Word {
            id: if index == 0 {
                cue.id.clone()
            } else {
                format!("{}:speech:{index}", cue.id)
            },
            text,
            start_us: first,
            end_us: last,
            character_timed: true,
        });
    }
    let first = result[0].start_us;
    let last = result.last().unwrap().end_us;
    if first < first_allowed {
        return Err(CueIssue::OutsideWindow {
            edge: "开头",
            time: first,
            limit: first_allowed,
        });
    }
    if last > last_allowed {
        return Err(CueIssue::OutsideWindow {
            edge: "结尾",
            time: last,
            limit: last_allowed,
        });
    }
    Ok(result)
}

pub(super) fn same_alignment_windows(cue: &Word, narrower: &[Word], wider: &[Word]) -> bool {
    let overlaps = |words: &[Word]| {
        words.first().is_some_and(|word| word.end_us > cue.start_us)
            && words.last().is_some_and(|word| word.start_us < cue.end_us)
    };
    narrower.len() == wider.len()
        && overlaps(narrower)
        && overlaps(wider)
        && narrower.iter().zip(wider).all(|(a, b)| {
            a.start_us.abs_diff(b.start_us) <= 30_000 && a.end_us.abs_diff(b.end_us) <= 30_000
        })
}

// Partial successes are retained. The caller decides which gaps need another
// model request and when two adjacent replacements can be committed together.
#[derive(Default)]
pub(super) struct Batch {
    pub(super) replacements: Vec<Refinement>,
    pub(super) issues: HashMap<String, CueIssue>,
}

impl Batch {
    // Called only for an all-supported batch; mixed chunks use local windows.
    pub(super) fn verify(
        &mut self,
        cues: &[Word],
        expected: usize,
        items: &[Item],
        original_words: &[Word],
        window: Range<i64>,
        track_bounds: &Range<i64>,
    ) {
        let (start, end) = (window.start, window.end);
        if items.len() == expected {
            let mut at = 0;
            for cue in cues {
                let count = units(&cue.text).unwrap().len();
                let margin = if cue.id.starts_with("speech:") {
                    ASR_TIMING_MARGIN_US
                } else {
                    0
                };
                let bounds = cue_context(cue, original_words, track_bounds);
                let first_allowed = cue
                    .start_us
                    .saturating_sub(margin)
                    .max(start)
                    .max(bounds.start);
                let last_allowed = cue.end_us.saturating_add(margin).min(end).min(bounds.end);
                match refine_cue(
                    cue,
                    &items[at..at + count],
                    start,
                    first_allowed,
                    last_allowed,
                ) {
                    Ok(words) => self.replacements.push((cue.clone(), words)),
                    Err(issue) => {
                        self.issues.insert(cue.id.clone(), issue);
                    }
                }
                at += count;
            }
        } else if cues.len() == 1 {
            self.issues
                .insert(cues[0].id.clone(), CueIssue::UnitMismatch);
        }
    }
}
