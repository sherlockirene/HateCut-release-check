use super::{
    asset_edits::apply_wave,
    error::{Error, Result},
    model::{
        Clip, Draft, Intent, IntentStatus, Mark, Operation, ProjectData, Snapshot, dictionary,
        validate_content_mark,
    },
    store::{Store, check_revision},
};
use crate::media::Asset;
use std::collections::HashSet;

fn source_id(id: &str) -> &str {
    id.split('~').next().unwrap_or(id)
}

fn find_clip<'a>(data: &'a ProjectData, id: &str) -> Result<&'a Clip> {
    data.clips
        .iter()
        .find(|clip| clip.id == source_id(id))
        .ok_or_else(|| Error::new("UNKNOWN_RANGE", format!("找不到范围 {id}。")))
}

fn validate(data: &ProjectData, draft: &Draft) -> Result<()> {
    let ids: HashSet<_> = draft.order.iter().collect();
    let invalid = || Error::new("INVALID_DRAFT", "序列包含重复、缺失或无效的引用。");
    if ids.len() != draft.order.len()
        || data.clips.iter().any(|clip| !ids.contains(&clip.id))
        || draft
            .deleted
            .iter()
            .chain(draft.moved.iter())
            .chain(draft.placements.keys())
            .any(|id| !ids.contains(id))
        || draft
            .placements
            .values()
            .any(|place| !data.groups.iter().any(|group| group.id == place.chapter))
    {
        return Err(invalid());
    }
    for id in &draft.order {
        find_clip(data, id)?;
    }
    Ok(())
}

pub(super) fn validate_seed(data: &ProjectData) -> Result<()> {
    let unique: HashSet<_> = data.clips.iter().map(|clip| &clip.id).collect();
    if data.clips.is_empty()
        || unique.len() != data.clips.len()
        || !data.source.start.is_finite()
        || !data.source.end.is_finite()
        || data.source.start < 0.0
        || data.source.end <= data.source.start
        || data.clips.iter().any(|clip| {
            !clip.span.start.is_finite()
                || !clip.span.end.is_finite()
                || clip.span.start < data.source.start
                || clip.span.end > data.source.end
                || clip.span.end <= clip.span.start
                || clip.id.contains('~')
                || clip.id.is_empty()
                || !data.groups.iter().any(|group| group.id == clip.group)
        })
    {
        return Err(Error::new(
            "INVALID_PROJECT",
            "项目包含无效的源素材范围、分组或标识。",
        ));
    }
    validate(data, &data.initial_draft)
}

pub fn apply_operations(
    data: &ProjectData,
    draft: &Draft,
    operations: &[Operation],
) -> Result<Draft> {
    apply_with_assets(data, draft, &[], operations)
}

fn apply_with_assets(
    data: &ProjectData,
    draft: &Draft,
    assets: &[Asset],
    operations: &[Operation],
) -> Result<Draft> {
    if operations.is_empty() {
        return Err(Error::new("EMPTY_EDIT", "至少需要一项剪辑操作。"));
    }
    let mut next = draft.clone();
    for operation in operations {
        let ids = match operation {
            Operation::Delete { ids } | Operation::Move { ids, .. } => ids,
            Operation::WaveDelete {
                asset_id,
                start_us,
                end_us,
            } => {
                apply_wave(
                    &mut next,
                    assets,
                    asset_id,
                    *start_us,
                    *end_us,
                    None,
                    vec![],
                )?;
                continue;
            }
            Operation::WaveMute {
                asset_id,
                start_us,
                end_us,
                stream,
                keep_streams,
            } => {
                apply_wave(
                    &mut next,
                    assets,
                    asset_id,
                    *start_us,
                    *end_us,
                    Some(*stream),
                    keep_streams.clone(),
                )?;
                continue;
            }
        };
        let selected: HashSet<_> = ids.iter().collect();
        if ids.is_empty()
            || selected.len() != ids.len()
            || ids.iter().any(|id| !next.order.contains(id))
        {
            return Err(Error::new(
                "UNKNOWN_RANGE",
                "请提供序列中现有且明确的范围 ID。",
            ));
        }
        if ids.iter().any(|id| next.deleted.contains(id)) {
            return Err(Error::new(
                "RANGE_DELETED",
                "选区包含已删除的内容，请重新查找。",
            ));
        }
        match operation {
            Operation::Delete { ids } => {
                for id in ids {
                    if let Some(reason) = &find_clip(data, id)?.risk {
                        return Err(Error::new(
                            "RISK_REVIEW_REQUIRED",
                            format!("范围 {id} 需要在桌面试听后手动决定是否删除。{reason}"),
                        ));
                    }
                }
                next.deleted.extend(ids.iter().cloned());
            }
            Operation::Move { before, .. } => {
                if before.as_ref().is_some_and(|anchor| {
                    selected.contains(anchor)
                        || !next.order.contains(anchor)
                        || next.deleted.contains(anchor)
                }) {
                    return Err(Error::new(
                        "INVALID_ANCHOR",
                        "移动目标必须是选区之外仍保留的范围。",
                    ));
                }
                let moving: Vec<_> = next
                    .order
                    .iter()
                    .filter(|id| selected.contains(id))
                    .cloned()
                    .collect();
                next.order.retain(|id| !selected.contains(id));
                let index = before
                    .as_ref()
                    .and_then(|id| next.order.iter().position(|item| item == id))
                    .unwrap_or(next.order.len());
                for id in &moving {
                    if !next.moved.contains(id) {
                        next.moved.push(id.clone());
                    }
                }
                next.order.splice(index..index, moving);
            }
            Operation::WaveDelete { .. } | Operation::WaveMute { .. } => unreachable!(),
        }
    }
    validate(data, &next)?;
    Ok(next)
}

pub fn spans(data: &ProjectData, draft: &Draft) -> Result<Vec<[f64; 2]>> {
    let mut result: Vec<[f64; 2]> = Vec::new();
    let deleted: HashSet<_> = draft.deleted.iter().collect();
    for id in &draft.order {
        if deleted.contains(id) {
            continue;
        }
        let span = &find_clip(data, id)?.span;
        if let Some(last) = result
            .last_mut()
            .filter(|last| (last[1] - span.start).abs() < 0.0001)
        {
            last[1] = span.end;
        } else {
            result.push([span.start, span.end]);
        }
    }
    Ok(result)
}

impl Store {
    pub fn commit(&self, revision: u64, mut draft: Draft) -> Result<Snapshot> {
        self.write(|state| {
            check_revision(&state.current, revision)?;
            draft.legacy_wave.clear();
            draft.source_sequences = state.current.draft.source_sequences.clone();
            draft.main_sequence = state.current.draft.main_sequence.clone();
            draft.primary_streams = state.current.draft.primary_streams.clone();
            validate(&state.current.data, &draft)?;
            if state.current.draft == draft {
                return Ok(false);
            }
            state.apply(draft);
            Ok(true)
        })
    }

    pub fn submit(
        &self,
        base_revision: u64,
        title: &str,
        operations: Vec<Operation>,
    ) -> Result<Snapshot> {
        if title.trim().is_empty() {
            return Err(Error::new("INVALID_INTENT", "请提供剪辑意向说明。"));
        }
        self.write(|state| {
            check_revision(&state.current, base_revision)?;
            apply_with_assets(
                &state.current.data,
                &state.current.draft,
                &state.current.assets,
                &operations,
            )?;
            let id = state.current.intents.len() as u64 + 1;
            state.current.intents.push(Intent {
                id,
                title: title.trim().into(),
                base_revision,
                status: IntentStatus::Pending,
                operations,
            });
            Ok(true)
        })
    }

    pub fn approve(&self, id: u64) -> Result<Snapshot> {
        self.write(|state| {
            let index = intent_index(&state.current, id)?;
            let intent = &state.current.intents[index];
            if intent.status != IntentStatus::Pending {
                return Ok(false);
            }
            check_revision(&state.current, intent.base_revision)?;
            state.current.intents[index].status = IntentStatus::Approved;
            Ok(true)
        })
    }

    pub fn apply_intent(&self, id: u64) -> Result<Snapshot> {
        self.write(|state| {
            let index = intent_index(&state.current, id)?;
            let intent = &state.current.intents[index];
            match intent.status {
                IntentStatus::Applied => return Ok(false),
                IntentStatus::Pending => {
                    return Err(Error::new("INTENT_NOT_APPROVED", "剪辑意向尚未确认。"));
                }
                IntentStatus::Approved => {}
            }
            check_revision(&state.current, intent.base_revision)?;
            let next = apply_with_assets(
                &state.current.data,
                &state.current.draft,
                &state.current.assets,
                &intent.operations,
            )?;
            state.apply(next);
            state.current.intents[index].status = IntentStatus::Applied;
            Ok(true)
        })
    }

    pub fn add_mark(&self, mut mark: Mark) -> Result<Snapshot> {
        validate_content_mark(&mark)?;
        self.write(|state| {
            for id in &mark.anchor.ids {
                find_clip(&state.current.data, id)?;
            }
            mark.id = format!("shared-mark-{}", state.current.change + 1);
            state.current.data.marks.push(mark);
            Ok(true)
        })
    }
}

fn intent_index(state: &Snapshot, id: u64) -> Result<usize> {
    state
        .intents
        .iter()
        .position(|intent| intent.id == id)
        .ok_or_else(|| Error::new("INTENT_NOT_FOUND", "找不到剪辑意向。"))
}

pub fn document(snapshot: &Snapshot, original: bool) -> Result<Vec<serde_json::Value>> {
    let mut cursor = 0.0;
    let original_ids: Vec<_> = snapshot.data.clips.iter().map(|clip| &clip.id).collect();
    let ids: Vec<_> = if original {
        original_ids
    } else {
        snapshot.draft.order.iter().collect()
    };
    ids.into_iter().map(|id| {
        let clip = find_clip(&snapshot.data, id)?;
        let deleted = !original && snapshot.draft.deleted.contains(id);
        let start = cursor;
        if !deleted { cursor += clip.span.end - clip.span.start; }
        Ok(serde_json::json!({
            "id": id, "sourceId": clip.id, "text": clip.text, "group": clip.group, "risk": clip.risk,
            "start": clip.span.start, "end": clip.span.end, "sequenceStart": start, "sequenceEnd": cursor, "deleted": deleted,
            "moved": !original && snapshot.draft.moved.contains(id)
        }))
    }).collect()
}

pub fn find_marks(snapshot: &Snapshot, preset: Option<&str>) -> Result<Vec<serde_json::Value>> {
    let list = dictionary()?;
    let types = if let Some(preset) = preset {
        Some(
            list["presets"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["code"] == preset))
                .and_then(|item| item["types"].as_array())
                .ok_or_else(|| Error::new("UNKNOWN_PRESET", "标记预设不存在。"))?,
        )
    } else {
        None
    };
    let rows = document(snapshot, false)?;
    let mut result = Vec::new();
    for mark in &snapshot.data.marks {
        if types.is_some_and(|kinds| !kinds.iter().any(|kind| kind == &mark.kind)) {
            continue;
        }
        let ids: HashSet<_> = mark.anchor.ids.iter().map(String::as_str).collect();
        let label = list["types"]
            .as_array()
            .and_then(|kinds| kinds.iter().find(|kind| kind["code"] == mark.kind))
            .and_then(|kind| kind["label"].as_str())
            .unwrap_or(&mark.kind);
        let mut current = Vec::new();
        for row in &rows {
            let key = if mark.anchor.scope == "source" {
                "sourceId"
            } else {
                "id"
            };
            if row[key].as_str().is_some_and(|id| ids.contains(id)) {
                current.push(row);
            } else if !current.is_empty() {
                result.push(serde_json::json!({ "mark": mark, "label": label, "ranges": std::mem::take(&mut current) }));
            }
        }
        if !current.is_empty() {
            result.push(serde_json::json!({ "mark": mark, "label": label, "ranges": current }));
        }
    }
    result.sort_by(|a, b| {
        let start = |item: &serde_json::Value| {
            item["ranges"][0]["sequenceStart"]
                .as_f64()
                .unwrap_or_default()
        };
        start(a).total_cmp(&start(b))
    });
    Ok(result)
}
