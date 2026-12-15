use super::{
    error::{Error, Result},
    model::Snapshot,
    store::{Store, check_revision},
};
use crate::{media::Asset, timeline, wave};
use std::path::Path;

pub(super) fn render_request(
    revision: u64,
    window: Option<(u64, u64)>,
    stream: Option<usize>,
) -> Result<crate::playback::PlayRequest> {
    if window.is_some_and(|(start, end)| end.saturating_sub(start) > 20_000_000) {
        return Err(Error::new("INVALID_WAVE_RANGE", "单次剪后试听最多 20 秒。"));
    }
    let (start_us, end_us) = window.map_or((0, None), |(start, end)| (start, Some(end)));
    Ok(crate::playback::PlayRequest {
        revision,
        audio_revision: None,
        stream,
        start_us,
        end_us,
        original: false,
    })
}
pub(super) fn frame_to_us(frame: u64) -> u64 {
    ((u128::from(frame) * 1_000_000) / u128::from(wave::RATE)) as u64
}

fn check_playback_revision(
    snapshot: &Snapshot,
    request: &crate::playback::PlayRequest,
) -> Result<()> {
    let Some(expected) = request.audio_revision else {
        return check_revision(snapshot, request.revision);
    };
    if expected != snapshot.audio_revision() {
        return Err(Error::new(
            "VERSION_CONFLICT",
            "音频序列已更新，请重新定位。",
        ));
    }
    Ok(())
}

impl Store {
    pub fn wave_info(&self, id: &str) -> Result<wave::View> {
        Self::wave_view(&self.snapshot()?, id)
    }

    pub(super) fn wave_view(snapshot: &Snapshot, id: &str) -> Result<wave::View> {
        let (asset, edit) = Self::wave_data(snapshot, id)?;
        Ok(wave::View {
            revision: snapshot.revision,
            audio_revision: snapshot.audio_revision(),
            sample_rate: wave::RATE,
            sample_count: edit.len(),
            source_frames: wave::source_frames(asset)?,
            kept: edit.kept,
            mutes: edit.mutes,
            can_undo: snapshot.can_undo,
            can_redo: snapshot.can_redo,
        })
    }

    pub(super) fn wave_data<'a>(
        snapshot: &'a Snapshot,
        id: &str,
    ) -> Result<(&'a Asset, wave::Edit)> {
        let asset = snapshot
            .assets
            .iter()
            .find(|asset| asset.id == id)
            .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))?;
        let edit = snapshot.draft.asset_edit(asset)?;
        Ok((asset, edit))
    }

    pub(crate) fn timeline_playback_plan(
        &self,
        request: &crate::playback::PlayRequest,
    ) -> Result<wave::PlaybackPlan> {
        let snapshot = self.snapshot()?;
        check_playback_revision(&snapshot, request)?;
        if request.original || request.stream.is_some() {
            return Err(Error::new(
                "INVALID_TIMELINE",
                "主序列按各片段的源轨配置播放。",
            ));
        }
        let cache = crate::pcm_cache::directory(&self.0);
        snapshot
            .draft
            .project_sequence(&snapshot.assets)?
            .plan(cache, &snapshot, request)
    }

    pub fn timeline_cache_view(&self, revision: u64) -> Result<wave::CacheView> {
        let request = render_request(revision, None, None)?;
        self.playback_cache_view(None, &request)
    }

    pub fn timeline_render(
        &self,
        revision: u64,
        window: Option<(u64, u64)>,
        output: &Path,
    ) -> Result<u64> {
        let request = render_request(revision, window, None)?;
        let plan = self.timeline_playback_plan(&request)?;
        wave::render_wav(&plan, output, window.is_some())
    }

    pub(crate) fn wave_playback_plan(
        &self,
        id: &str,
        request: &crate::playback::PlayRequest,
    ) -> Result<wave::PlaybackPlan> {
        let snapshot = self.snapshot()?;
        check_playback_revision(&snapshot, request)?;
        let asset = timeline::find_asset(&snapshot.assets, id)?;
        if let Some(stream) = request.stream {
            asset.track(stream)?;
        }
        let cache = crate::pcm_cache::directory(&self.0);
        snapshot
            .draft
            .asset_sequence(asset, request.original)?
            .plan(cache, &snapshot, request)
    }

    pub fn wave_render(
        &self,
        id: &str,
        revision: u64,
        stream: Option<usize>,
        window: Option<(u64, u64)>,
        path: &Path,
    ) -> Result<u64> {
        let request = render_request(revision, window, stream)?;
        let plan = self.wave_playback_plan(id, &request)?;
        wave::render_wav(&plan, path, window.is_some())
    }

    pub fn track_waveform(&self, asset: &Asset, stream: usize) -> Result<Vec<f32>> {
        let _project = crate::speech::timing::waveform(&self.0);
        crate::pcm_cache::waveform(&crate::pcm_cache::directory(&self.0), asset, stream)
    }

    pub fn wave_cache_view(
        &self,
        id: &str,
        revision: u64,
        stream: Option<usize>,
        original: bool,
    ) -> Result<wave::CacheView> {
        let request = crate::playback::PlayRequest {
            revision,
            audio_revision: None,
            stream,
            original,
            start_us: 0,
            end_us: None,
        };
        self.playback_cache_view(Some(id), &request)
    }

    pub(crate) fn playback_cache_view(
        &self,
        asset: Option<&str>,
        request: &crate::playback::PlayRequest,
    ) -> Result<wave::CacheView> {
        let plan = match asset {
            Some(id) => self.wave_playback_plan(id, request)?,
            None => self.timeline_playback_plan(request)?,
        };
        wave::cache_view(&plan)
    }

    pub fn wave_prepare(
        &self,
        id: &str,
        stream: Option<usize>,
    ) -> Result<crate::pcm_cache::PreparedPcm> {
        let asset = self.asset(id)?;
        let cache = crate::pcm_cache::directory(&self.0);
        let stream = stream.unwrap_or(asset.media.primary_stream_index);
        let (_, prepared) =
            crate::pcm_cache::open(&cache, &asset, stream, wave::source_frames(&asset)?)?;
        Ok(prepared)
    }

    pub fn wave_clear_cache(&self) -> Result<u64> {
        self.snapshot()?;
        crate::pcm_cache::clear(&crate::pcm_cache::directory(&self.0))
    }
}
