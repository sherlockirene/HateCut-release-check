//! Translate one completed model response into source-time candidates. The
//! queue still owns the worker, publication and checks against the live document.
use super::{Chunk, Error, Result};
use crate::{
    media::Word,
    speech::{Emotion, SourceEmotion, SpeechResult, seams},
};
use std::ops::Range;

pub(super) struct Transcription {
    pub(super) inferred: Vec<Word>,
    pub(super) emotion: Option<SourceEmotion>,
    pub(super) review: bool,
}

pub(super) fn assemble(
    result: SpeechResult,
    chunk: &Chunk,
    model: &str,
    window: Range<i64>,
    owned: Range<i64>,
    planned: bool,
    annotate: bool,
) -> Result<Transcription> {
    let (start, end) = (window.start, window.end);
    let mut inferred = Vec::new();
    let mut review = false;
    if annotate && result.annotations.is_none() {
        return Err(Error::new(
            "SPEECH_EMOTION_UNSUPPORTED",
            "当前转写模型未提供情绪识别。",
        ));
    }
    let emotion = result
        .annotations
        .into_iter()
        .flatten()
        .find_map(|annotation| {
            let emotion = Emotion::parse(&annotation.value)?;
            let offset = |ms: i64| ms.saturating_mul(1000);
            let first = start
                .saturating_add(offset(annotation.start_ms))
                .max(owned.start);
            let last = start
                .saturating_add(offset(annotation.end_ms))
                .min(owned.end);
            (annotation.kind == "emotion" && first < last).then(|| SourceEmotion {
                id: format!("speech-emotion:{}", chunk.id),
                emotion,
                start_us: first,
                end_us: last,
                stream: chunk.stream,
                model: model.to_owned(),
            })
        });
    let mut last = start;
    for item in result.items.into_iter().filter(|_| !annotate) {
        if item.start_ms < 0 || item.end_ms < 0 {
            review = true;
            continue;
        }
        let first = start.saturating_add(item.start_ms.saturating_mul(1000));
        let limit = start
            .saturating_add(item.end_ms.saturating_mul(1000))
            .min(end);
        if first < last || limit <= first || item.text.trim().is_empty() {
            review = true;
            continue;
        }
        last = limit;
        if planned && !seams::owns(owned.clone(), first, limit) {
            continue;
        }
        inferred.push(Word {
            id: format!("speech:{}:{}", chunk.id, inferred.len()),
            text: item.text,
            start_us: first,
            end_us: limit,
            character_timed: false,
        });
    }
    Ok(Transcription {
        inferred,
        emotion,
        review,
    })
}
