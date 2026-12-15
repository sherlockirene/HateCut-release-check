//! Provider-independent speech worker interface.
pub(crate) mod performance;
pub(crate) mod seams;
pub(crate) mod segmentation;
pub(crate) mod timing;
mod worker;

pub(crate) use worker::{Profile, Profiles, Worker};

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize)]
#[serde(tag = "op", rename_all_fields = "camelCase", rename_all = "snake_case")]
pub(crate) enum Request<'a> {
    Vad {
        audio: &'a Path,
    },
    Transcribe {
        audio: &'a Path,
        owned_start_ms: u64,
        owned_end_ms: u64,
    },
    Punctuate {
        text: &'a str,
    },
    Align {
        audio: &'a Path,
        units: &'a [char],
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Item {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// Provider-independent classifications shown as non-editable manuscript metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Emotion {
    Happy,
    Sad,
    Angry,
    Fearful,
    Disgusted,
    Surprised,
}

impl Emotion {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "happy" => Some(Self::Happy),
            "sad" => Some(Self::Sad),
            "angry" => Some(Self::Angry),
            "fearful" => Some(Self::Fearful),
            "disgusted" => Some(Self::Disgusted),
            "surprised" => Some(Self::Surprised),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceEmotion {
    pub id: String,
    pub emotion: Emotion,
    pub start_us: i64,
    pub end_us: i64,
    pub stream: usize,
    pub model: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Annotation {
    pub kind: String,
    pub value: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SpeechResult {
    pub items: Vec<Item>,
    #[serde(default)]
    pub annotations: Option<Vec<Annotation>>,
}

pub(crate) fn source_emotion_at(
    emotions: &[SourceEmotion],
    source_us: i64,
) -> Option<&SourceEmotion> {
    let i = emotions.partition_point(|item| item.end_us <= source_us);
    emotions.get(i).filter(|item| item.start_us <= source_us)
}

#[cfg(test)]
mod seam_tests {
    use super::seams::{boundary, owns, same_occurrence};

    #[test]
    fn boundaries_move_to_sustained_quiet_and_keep_context_in_continuous_speech() {
        let active = vec![0.20; 100];
        let mut pause = active.clone();
        pause[21..40].fill(0.001);
        let cut = boundary(16_000_000, &pause);
        assert_eq!(cut.at_us, 15_600_000);
        assert_eq!(cut.context_us, 0);
        let cut = boundary(16_000_000, &active);
        assert_eq!(cut.at_us, 16_000_000);
        assert_eq!(cut.context_us, 600_000);
    }

    #[test]
    fn ownership_and_text_matching_preserve_real_repetitions() {
        assert!(owns(15_000_000..16_000_000, 15_400_000, 16_100_000));
        assert!(!owns(16_000_000..17_000_000, 15_400_000, 16_100_000));
        assert!(same_occurrence("好，好。", 100..600, "好好", 150..590));
        assert!(!same_occurrence("好", 100..240, "好", 230..360));
        assert!(!same_occurrence("好好", 100..600, "好", 100..600));
    }
}

#[cfg(test)]
mod annotation_tests {
    use super::{Emotion, SpeechResult};

    #[test]
    fn legacy_and_unknown_annotations_do_not_block_text() {
        let legacy: SpeechResult =
            serde_json::from_str(r#"{"items":[{"text":"原话","startMs":0,"endMs":20}]}"#).unwrap();
        assert!(legacy.annotations.is_none());
        let rich: SpeechResult = serde_json::from_str(r#"{"items":[],"annotations":[{"kind":"emotion","value":"happy","startMs":1,"endMs":20},{"kind":"future","value":"other","startMs":1,"endMs":20}]}"#).unwrap();
        let annotations = rich.annotations.unwrap();
        assert_eq!(annotations.len(), 2);
        assert_eq!(Emotion::parse(&annotations[0].value), Some(Emotion::Happy));
        assert_eq!(Emotion::parse("neutral"), None);
        assert_eq!(Emotion::parse("unknown"), None);
    }
}

pub(crate) mod punctuation;
