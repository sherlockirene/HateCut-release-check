use super::{
    error::{Error, Result},
    model::Draft,
    store::{Store, check_revision},
};
use crate::{media::Asset, wave};
use std::collections::HashSet;

impl Store {
    pub fn wave_edit(
        &self,
        id: &str,
        revision: u64,
        start: u64,
        end: u64,
        stream: Option<usize>,
        keep: Vec<usize>,
    ) -> Result<wave::View> {
        let snapshot = self.write(|state| {
            check_revision(&state.current, revision)?;
            let mut next = state.current.draft.clone();
            apply_wave(
                &mut next,
                &state.current.assets,
                id,
                start,
                end,
                stream,
                keep,
            )?;
            state.apply(next);
            Ok(true)
        })?;
        Self::wave_view(&snapshot, id)
    }

    pub fn move_wave(
        &self,
        id: &str,
        revision: u64,
        start: u64,
        end: u64,
        before: u64,
    ) -> Result<wave::View> {
        let snapshot = self.write(|state| {
            check_revision(&state.current, revision)?;
            let (_, mut edit) = Self::wave_data(&state.current, id)?;
            if !edit.move_range(start, end, before)? {
                return Ok(false);
            }
            let mut next = state.current.draft.clone();
            next.save_asset_edit(id, edit);
            state.apply(next);
            Ok(true)
        })?;
        Self::wave_view(&snapshot, id)
    }

    pub fn delete_words(
        &self,
        id: &str,
        stream: usize,
        revision: u64,
        words: Vec<String>,
    ) -> Result<wave::View> {
        let snapshot = self.write_transaction(|state, db| {
            check_revision(&state.current, revision)?;
            let (asset, mut edit) = Self::wave_data(&state.current, id)?;
            asset.track(stream)?;
            let primary = state
                .current
                .draft
                .primary_streams
                .get(id)
                .copied()
                .unwrap_or(asset.media.primary_stream_index);
            if stream != primary {
                return Err(Error::new(
                    "PRIMARY_TRACK_REQUIRED",
                    "只有主轨文稿可同步删除所有轨。独立轨请用区间静音。",
                ));
            }
            if !asset.aligned_streams.contains(&stream) {
                return Err(Error::new(
                    "ALIGNMENT_NOT_READY",
                    "该轨还没有可用的对齐文稿。",
                ));
            }
            let doc = Self::read_track_document(db, id, stream)?;
            let requested: HashSet<_> = words.iter().map(String::as_str).collect();
            let selected: Vec<_> = doc
                .words
                .iter()
                .filter(|word| requested.contains(word.id.as_str()))
                .collect();
            if selected.is_empty() || selected.len() != requested.len() {
                return Err(Error::new("UNKNOWN_RANGE", "请提供该轨中有效的文字 ID。"));
            }
            let origin = asset.media.start_us.unwrap_or(0);
            edit.delete_source(selected.into_iter().map(|word| {
                (
                    word.start_us.saturating_sub(origin).max(0) as u64,
                    word.end_us.saturating_sub(origin).max(0) as u64,
                )
            }))?;
            let mut next = state.current.draft.clone();
            next.save_asset_edit(id, edit);
            state.apply(next);
            Ok(true)
        })?;
        Self::wave_view(&snapshot, id)
    }
}

pub(super) fn apply_wave(
    draft: &mut Draft,
    assets: &[Asset],
    id: &str,
    start: u64,
    end: u64,
    stream: Option<usize>,
    keep: Vec<usize>,
) -> Result<()> {
    let asset = assets
        .iter()
        .find(|asset| asset.id == id)
        .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))?;
    let mut asset = asset.clone();
    if let Some(&stream) = draft.primary_streams.get(id) {
        asset.media.primary_stream_index = stream;
    }
    let mut edit = draft.asset_edit(&asset)?;
    edit.change(&asset, start, end, stream, keep)?;
    draft.save_asset_edit(id, edit);
    Ok(())
}
