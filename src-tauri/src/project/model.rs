use super::error::{Error, Result};
use crate::{
    media::{Asset, StructureEntry},
    timeline, wave,
};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Span {
    pub start: f64,
    pub end: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub id: String,
    #[serde(flatten)]
    pub span: Span,
    pub text: String,
    pub group: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub id: u32,
    pub start: f64,
    pub label: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub chapter: u32,
    pub paragraph: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub primary_streams: BTreeMap<String, usize>,
    #[serde(default, rename = "wave", skip_serializing)]
    pub(super) legacy_wave: BTreeMap<String, wave::Edit>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_sequences: BTreeMap<String, timeline::Sequence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_sequence: Option<timeline::Sequence>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) track_structure: BTreeMap<String, BTreeMap<usize, Vec<StructureEntry>>>,
    pub order: Vec<String>,
    pub deleted: Vec<String>,
    #[serde(default)]
    pub moved: Vec<String>,
    #[serde(default)]
    pub placements: BTreeMap<String, Placement>,
}

impl Draft {
    pub(super) fn migrate_timeline(&mut self) {
        for (id, edit) in std::mem::take(&mut self.legacy_wave) {
            let sequence = timeline::Sequence::reconcile_asset(&id, None, edit);
            self.source_sequences.entry(id).or_insert(sequence);
        }
    }

    pub(super) fn asset_edit(&self, asset: &Asset) -> Result<wave::Edit> {
        match self.source_sequences.get(&asset.id) {
            Some(sequence) => Ok(sequence.as_asset_edit()),
            None => wave::Edit::original(asset),
        }
    }

    pub(super) fn asset_sequence(
        &self,
        asset: &Asset,
        original: bool,
    ) -> Result<Cow<'_, timeline::Sequence>> {
        if !original && let Some(sequence) = self.source_sequences.get(&asset.id) {
            return Ok(Cow::Borrowed(sequence));
        }
        Ok(Cow::Owned(timeline::Sequence::reconcile_asset(
            &asset.id,
            None,
            wave::Edit::original(asset)?,
        )))
    }

    pub(crate) fn project_sequence(&self, assets: &[Asset]) -> Result<Cow<'_, timeline::Sequence>> {
        match (self.main_sequence.as_ref(), assets.first()) {
            (Some(sequence), _) => Ok(Cow::Borrowed(sequence)),
            (None, Some(asset)) => self.asset_sequence(asset, false),
            (None, None) => Ok(Cow::default()),
        }
    }

    pub(super) fn save_asset_edit(&mut self, id: &str, edit: wave::Edit) {
        let sequence = timeline::Sequence::reconcile_asset(id, self.source_sequences.get(id), edit);
        self.source_sequences.insert(id.to_owned(), sequence);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MarkAnchor {
    pub scope: String,
    pub ids: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Mark {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub origin: String,
    pub anchor: MarkAnchor,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectData {
    pub source: Span,
    pub groups: Vec<Group>,
    pub clips: Vec<Clip>,
    pub paragraph_starts: Vec<String>,
    pub initial_draft: Draft,
    #[serde(default)]
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Operation {
    Delete {
        ids: Vec<String>,
    },
    Move {
        ids: Vec<String>,
        before: Option<String>,
    },
    WaveDelete {
        asset_id: String,
        start_us: u64,
        end_us: u64,
    },
    WaveMute {
        asset_id: String,
        start_us: u64,
        end_us: u64,
        stream: usize,
        #[serde(default)]
        keep_streams: Vec<usize>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IntentStatus {
    Pending,
    Approved,
    Applied,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Intent {
    pub id: u64,
    pub title: String,
    pub base_revision: u64,
    pub status: IntentStatus,
    pub operations: Vec<Operation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub data: ProjectData,
    #[serde(default)]
    pub assets: Vec<Asset>,
    pub revision: u64,
    #[serde(default)]
    pub(super) audio_revision: Option<u64>,
    pub change: u64,
    pub draft: Draft,
    pub intents: Vec<Intent>,
    pub can_undo: bool,
    pub can_redo: bool,
}

impl Snapshot {
    pub(crate) fn audio_revision(&self) -> u64 {
        self.audio_revision.unwrap_or(self.revision)
    }

    pub(super) fn replace_draft(&mut self, draft: Draft) -> Draft {
        let same_main = match (&self.draft.main_sequence, &draft.main_sequence) {
            (Some(before), Some(after)) => before.same_audio(after),
            (None, None) => true,
            _ => false,
        };
        let same_sources = self.draft.source_sequences.len() == draft.source_sequences.len()
            && self.draft.source_sequences.iter().all(|(id, before)| {
                draft
                    .source_sequences
                    .get(id)
                    .is_some_and(|after| before.same_audio(after))
            });
        if !same_main || !same_sources || self.draft.primary_streams != draft.primary_streams {
            self.audio_revision = Some(self.audio_revision() + 1);
        }
        self.revision += 1;
        std::mem::replace(&mut self.draft, draft)
    }

    pub(super) fn with_routes(mut self) -> Self {
        for asset in &mut self.assets {
            if let Some(&stream) = self.draft.primary_streams.get(&asset.id) {
                asset.media.primary_stream_index = stream;
            }
        }
        self
    }
}

pub(super) fn validate_content_mark(mark: &Mark) -> Result<()> {
    let dictionary = dictionary()?;
    let kind = dictionary["types"]
        .as_array()
        .and_then(|types| types.iter().find(|kind| kind["code"] == mark.kind))
        .ok_or_else(|| Error::new("INVALID_MARK", "请选择字典中的标记类型。"))?;
    if mark.anchor.scope != "source"
        || kind["scope"] != "source"
        || mark.anchor.ids.is_empty()
        || !matches!(mark.origin.as_str(), "user" | "agent")
        || kind["requiresNote"] == true && mark.note.trim().is_empty()
    {
        return Err(Error::new("INVALID_MARK", "标记范围、来源或理由无效。"));
    }
    Ok(())
}

pub fn dictionary() -> Result<serde_json::Value> {
    Ok(serde_json::from_str(include_str!(
        "../../../docs/mark-taxonomy.json"
    ))?)
}
