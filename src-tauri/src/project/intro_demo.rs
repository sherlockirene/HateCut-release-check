//! Seeds an ordinary writable project using the same edits as the editor.
use super::{store::Store, text_delete::TextDeleteSlice};
use crate::{
    editing::manuscript_projection::Word as ProjectedWord,
    live::{Error, Result},
    media::{StructureKind, TrackDocument, Word},
    timeline::{EditCommand, TextTarget},
    wave,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const SCRIPT: &str = include_str!("../../resources/intro-demo/script.json");
pub(crate) const AUDIO: &str = "recording.flac";
pub(crate) const TIMING: &str = "timing.json";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Script {
    schema_version: u32,
    title: String,
    lines: Vec<Line>,
    chapters: BTreeMap<String, String>,
    marks: Vec<Mark>,
    rough: Rough,
    fine: Cuts,
}

#[derive(Deserialize)]
struct Line {
    id: String,
    speaker: String,
    text: String,
}

#[derive(Deserialize)]
struct Mark {
    cue: String,
    kind: String,
    note: String,
}

#[derive(Deserialize)]
struct Rough {
    cuts: Vec<String>,
    #[serde(rename = "move")]
    reorder: Reorder,
}

#[derive(Deserialize)]
struct Cuts {
    cuts: Vec<String>,
}

#[derive(Deserialize)]
struct Reorder {
    cue: String,
    before: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Timing {
    schema_version: u32,
    sample_rate: u64,
    source_frames: u64,
    lines: Vec<Boundary>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Boundary {
    id: String,
    end_frame: u64,
}

fn invalid(detail: &str) -> Error {
    Error::new("DEMO_ASSET_INVALID", format!("示例素材不可用：{detail}"))
}

fn io(error: std::io::Error) -> Error {
    Error::new("DEMO_IO", format!("无法创建示例项目：{error}"))
}

fn caption_document(script: &Script, timing: &Timing) -> Result<TrackDocument> {
    if script.schema_version != 1
        || timing.schema_version != 1
        || timing.sample_rate != wave::RATE
        || !(270 * wave::RATE..=330 * wave::RATE).contains(&timing.source_frames)
        || script.lines.len() != timing.lines.len()
    {
        return Err(invalid("录音版本、采样率或时长与字幕不匹配。"));
    }
    let mut start = 0;
    let mut words = Vec::with_capacity(script.lines.len());
    let micros = |frame: u64| (frame * 1_000_000 / wave::RATE) as i64;
    for (line, cue) in script.lines.iter().zip(&timing.lines) {
        if cue.id != line.id || cue.end_frame <= start || cue.end_frame > timing.source_frames {
            return Err(invalid("字幕顺序或起止位置不匹配。"));
        }
        words.push(Word {
            id: line.id.clone(),
            text: format!("{}：{}", line.speaker, line.text),
            start_us: micros(start),
            end_us: micros(cue.end_frame),
            character_timed: false,
        });
        start = cue.end_frame;
    }
    if start != timing.source_frames {
        return Err(invalid("末句没有覆盖完整录音。"));
    }
    Ok(TrackDocument {
        words,
        marks: vec![],
        outline: vec![],
        structure: vec![],
        emotions: vec![],
    })
}

fn words(store: &Store) -> Result<Vec<ProjectedWord>> {
    Ok(serde_json::from_value(
        store.timeline_document()?["words"].take(),
    )?)
}

fn cue<'a>(rows: &'a [ProjectedWord], id: &str) -> Result<&'a ProjectedWord> {
    rows.iter()
        .find(|row| row.word_id == id && !row.partial)
        .ok_or_else(|| invalid("找不到示例中要操作的整句。"))
}

fn target(word: &ProjectedWord) -> TextTarget {
    TextTarget {
        clip_id: word.clip_id.clone(),
        word_id: word.word_id.clone(),
        expected_start_frame: Some(word.start_frame),
        expected_end_frame: Some(word.end_frame),
    }
}

fn annotate(store: &Store, script: &Script) -> Result<()> {
    let rows = words(store)?;
    for row in &rows {
        let structure = match script.chapters.get(&row.word_id) {
            Some(title) => StructureKind::Heading {
                level: 1,
                title: title.clone(),
            },
            None => StructureKind::Paragraph,
        };
        store.timeline_edit(
            store.snapshot()?.revision,
            EditCommand::SetStructure {
                target: target(row),
                structure,
                summary: None,
            },
        )?;
    }
    for mark in &script.marks {
        store.timeline_edit(
            store.snapshot()?.revision,
            EditCommand::AddMark {
                targets: vec![target(cue(&rows, &mark.cue)?)],
                kind: mark.kind.clone(),
                origin: "user".into(),
                note: mark.note.clone(),
            },
        )?;
    }
    Ok(())
}

fn remove_sentences(store: &Store, ids: &[String]) -> Result<()> {
    let rows = words(store)?;
    let selection = ids
        .iter()
        .map(|id| {
            let row = cue(&rows, id)?;
            Ok(TextDeleteSlice {
                id: row.id.clone(),
                text: row.text.clone(),
                from: 0,
                to: row.text.encode_utf16().count(),
                clip_id: Some(row.clip_id.clone()),
                word_id: Some(row.word_id.clone()),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let plan = store.prepare_text_delete(selection)?;
    store.apply_text_delete(plan, false)?;
    Ok(())
}

fn seed(store: &Store, audio: &Path, script: &Script, timing: &Timing) -> Result<()> {
    let document = caption_document(script, timing)?;
    store.rename_project(&script.title)?;
    let asset = store.add_asset(audio, None)?;
    if wave::source_frames(&asset)? != timing.source_frames {
        return Err(invalid("录音与字幕的实际总长度不同。"));
    }
    store.put_track_document(&asset.id, asset.media.primary_stream_index, document)?;
    store.speech_pause(&asset.id, asset.media.primary_stream_index)?;
    annotate(store, script)?;
    store.snapshot_create("01 原始访谈")?;
    remove_sentences(store, &script.rough.cuts)?;
    let rows = words(store)?;
    let moving = cue(&rows, &script.rough.reorder.cue)?;
    let before = cue(&rows, &script.rough.reorder.before)?;
    store.timeline_edit(
        store.snapshot()?.revision,
        EditCommand::MoveRange {
            start: moving.start_frame,
            end: moving.end_frame,
            before: before.start_frame,
        },
    )?;
    store.snapshot_create("02 粗剪：删冗余、调开场")?;
    remove_sentences(store, &script.fine.cuts)?;
    store.snapshot_create("03 精剪：去掉重复句")?;
    Ok(())
}

pub(crate) fn create(parent: &Path, resource: &Path) -> Result<PathBuf> {
    let script: Script = serde_json::from_str(SCRIPT)?;
    let timing: Timing =
        serde_json::from_reader(fs::File::open(resource.join(TIMING)).map_err(io)?)?;
    fs::create_dir_all(parent).map_err(io)?;
    let folder = tempfile::Builder::new()
        .prefix("街角的声音-")
        .tempdir_in(parent)
        .map_err(io)?;
    let audio = folder.path().join("街角的声音-原始访谈.flac");
    fs::copy(resource.join(AUDIO), &audio).map_err(io)?;
    let stage = tempfile::tempdir_in(folder.path()).map_err(io)?;
    let store = Store::create_empty(&stage.path().join("draft.podedit"))?;
    seed(&store, &audio, &script, &timing)?;
    let output = folder.path().join("街角的声音.podedit");
    store.save_copy(&output, Some(folder.path()))?;
    let _ = folder.keep();
    Ok(output)
}

#[cfg(test)]
#[path = "intro_demo_tests.rs"]
mod tests;
