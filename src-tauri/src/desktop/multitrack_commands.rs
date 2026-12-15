use crate::{
    live::{Error, Result, Store},
    media::{self, Asset, TrackDocument},
};
use serde::Serialize;
use std::{collections::BTreeMap, path::PathBuf};
use tauri::ipc::Response;

#[cfg(feature = "editor-test-timing")]
#[tauri::command]
pub async fn project_test_timing(
    path: PathBuf,
    event: Option<String>,
    duration_ms: Option<f64>,
    revision: Option<u64>,
) -> Result<bool> {
    task(move || {
        if let (Some(event), Some(ms)) = (event, duration_ms) {
            crate::test_timing::record(&path, &event, ms, revision);
        }
        Ok(crate::test_timing::enabled(&path))
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetList {
    #[serde(skip_serializing_if = "Option::is_none", rename = "retainPlayback")]
    retained: Option<bool>,
    change: u64,
    assets: Vec<Asset>,
    revision: u64,
    intents: Vec<crate::live::Intent>,
}

#[tauri::command]
pub async fn multitrack_open(path: PathBuf, create: bool) -> Result<()> {
    task(move || {
        let store = if create {
            Store::create_empty(&path)?
        } else {
            Store::open(&path)?
        };
        store.snapshot().map(|_| ())
    })
    .await
}

#[tauri::command]
pub async fn multitrack_assets(path: PathBuf, known: i64) -> Result<Option<AssetList>> {
    task(move || {
        let store = Store::open(&path)?;
        let snapshot = if let Ok(change) = u64::try_from(known) {
            store.since(change)?
        } else {
            Some(store.snapshot()?)
        };
        let retained = if known < 0 {
            Some(store.retain_playback()?)
        } else {
            None
        };
        Ok(snapshot.map(|state| AssetList {
            retained,
            change: state.change,
            assets: state.assets,
            revision: state.revision,
            intents: state.intents,
        }))
    })
    .await
}

#[tauri::command]
pub async fn multitrack_add(path: PathBuf, input: PathBuf) -> Result<Asset> {
    task(move || Store::open(&path)?.add_asset(&input, None)).await
}

#[tauri::command]
pub async fn multitrack_import(path: PathBuf, source: PathBuf) -> Result<BTreeMap<String, String>> {
    task(move || Store::open(&path)?.import_assets(&Store::open(&source)?)).await
}

#[tauri::command]
pub async fn multitrack_set_primary(
    path: PathBuf,
    asset_id: String,
    stream: usize,
    revision: Option<u64>,
) -> Result<Asset> {
    task(move || Store::open(&path)?.set_asset_primary(&asset_id, stream, revision)).await
}

#[tauri::command]
pub async fn multitrack_document(
    path: PathBuf,
    asset_id: String,
    stream: usize,
) -> Result<TrackDocument> {
    task(move || Store::open(&path)?.track_document(&asset_id, stream)).await
}

#[tauri::command]
pub async fn multitrack_add_mark(
    path: PathBuf,
    asset_id: String,
    stream: usize,
    revision: u64,
    mark: crate::live::Mark,
) -> Result<TrackDocument> {
    task(move || Store::open(&path)?.add_track_mark(&asset_id, stream, revision, mark)).await
}

#[tauri::command]
pub async fn multitrack_set_structure(
    path: PathBuf,
    asset_id: String,
    stream: usize,
    revision: u64,
    entry: media::StructureEntry,
) -> Result<TrackDocument> {
    task(move || Store::open(&path)?.set_track_structure(&asset_id, stream, revision, entry)).await
}

#[tauri::command]
pub async fn multitrack_import_srt(
    path: PathBuf,
    asset_id: String,
    stream: usize,
    input: PathBuf,
) -> Result<Asset> {
    task(move || Store::open(&path)?.import_track_srt(&asset_id, stream, &input)).await
}

#[tauri::command]
pub async fn multitrack_waveform(
    window: tauri::Window,
    path: PathBuf,
    session: u64,
    tracks: Vec<(String, Vec<usize>)>,
    events: tauri::ipc::Channel<(String, usize, Vec<f32>)>,
) -> Result<()> {
    use crate::project::background::{Wave, acquire};
    let wave = Wave::new(acquire(&path, window.label(), session)?);
    task(move || {
        let store = Store::open(&path)?;
        let root = crate::pcm_cache::directory(&path);
        let check = || {
            if wave.0.stopped() {
                Err(Error::new("AUDIO_CLOSED", "波形已暂停。"))
            } else {
                Ok(())
            }
        };
        // A single admitted batch survives unmount when the user opts in.
        // A disconnected view is not permission to start another session.
        for (id, streams) in tracks {
            check()?;
            let Ok(asset) = store.asset(&id) else {
                continue;
            };
            for stream in streams {
                check()?;
                let _clock = crate::speech::timing::waveform(&path);
                if let Ok(peaks) = crate::pcm_cache::waveform_until(&root, &asset, stream, &check) {
                    let _ = events.send((id.clone(), stream, peaks));
                }
            }
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn multitrack_preview(
    path: PathBuf,
    asset_id: String,
    stream: usize,
    start_us: u64,
    end_us: u64,
    review: Option<bool>,
) -> Result<Response> {
    task(move || {
        let store = Store::open(&path)?;
        if review == Some(true) {
            return Ok(Response::new(
                store.speech_review_audio(&asset_id, stream, start_us, end_us)?,
            ));
        }
        let asset = store.asset(&asset_id)?;
        let (data, _) = media::preview(&asset, stream, start_us, end_us)?;
        Ok(Response::new(data))
    })
    .await
}

async fn task<T: Send + 'static>(run: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(run)
        .await
        .map_err(|error| Error::new("PROJECT_IO", error.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedSource {
    path: PathBuf,
    stream: usize,
}

#[tauri::command]
pub async fn multitrack_create_from_media(
    app: tauri::AppHandle,
    input: PathBuf,
    document: Option<TrackDocument>,
) -> Result<CreatedSource> {
    use tauri::Manager;
    let root = app
        .path()
        .app_local_data_dir()
        .map_err(|error| Error::new("PROJECT_IO", error.to_string()))?
        .join("sources");
    task(move || {
        let error = |error: std::io::Error| Error::new("PROJECT_IO", error.to_string());
        std::fs::create_dir_all(&root).map_err(error)?;
        let folder = tempfile::Builder::new()
            .prefix("source-")
            .tempdir_in(root)
            .map_err(error)?;
        let file = folder.path().join("project.sqlite");
        let store = Store::create_empty(&file)?;
        let asset = store.add_asset(&input, None)?;
        if let Some(mut document) = document {
            let origin = asset.media.start_us.unwrap_or(0);
            for word in &mut document.words {
                word.start_us = word.start_us.saturating_add(origin);
                word.end_us = word.end_us.saturating_add(origin);
            }
            store.put_track_document(&asset.id, asset.media.primary_stream_index, document)?;
        }
        let _ = store.speech_enqueue(&asset.id, asset.media.primary_stream_index);
        Ok(CreatedSource {
            path: folder.keep().join("project.sqlite"),
            stream: asset.media.primary_stream_index,
        })
    })
    .await
}

#[tauri::command]
pub async fn multitrack_read_input(app: tauri::AppHandle, input: PathBuf) -> Result<Response> {
    use tauri_plugin_fs::FsExt;
    if !app.fs_scope().is_allowed(&input) {
        return Err(Error::new(
            "MEDIA_NOT_SELECTED",
            "请先通过导入窗口选择音频文件。",
        ));
    }
    task(move || {
        let data =
            std::fs::read(input).map_err(|error| Error::new("MEDIA_IO", error.to_string()))?;
        Ok(Response::new(data))
    })
    .await
}

#[tauri::command]
pub async fn wave_info(path: PathBuf, asset_id: String) -> Result<crate::wave::View> {
    task(move || Store::open(&path)?.wave_info(&asset_id)).await
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum WaveAction {
    Move {
        start_us: u64,
        end_us: u64,
        before_us: u64,
    },
    Delete {
        start_us: u64,
        end_us: u64,
    },
    Mute {
        start_us: u64,
        end_us: u64,
        stream: usize,
        keep_streams: Vec<usize>,
    },
    DeleteWords {
        stream: usize,
        ids: Vec<String>,
    },
    Undo,
    Redo,
}

#[tauri::command]
pub async fn wave_edit(
    path: PathBuf,
    asset_id: String,
    revision: u64,
    action: WaveAction,
) -> Result<crate::wave::View> {
    task(move || {
        let store = Store::open(&path)?;
        match action {
            WaveAction::Move {
                start_us,
                end_us,
                before_us,
            } => store.move_wave(&asset_id, revision, start_us, end_us, before_us),
            WaveAction::Delete { start_us, end_us } => {
                store.wave_edit(&asset_id, revision, start_us, end_us, None, vec![])
            }
            WaveAction::Mute {
                start_us,
                end_us,
                stream,
                keep_streams,
            } => store.wave_edit(
                &asset_id,
                revision,
                start_us,
                end_us,
                Some(stream),
                keep_streams,
            ),
            WaveAction::DeleteWords { stream, ids } => {
                store.delete_words(&asset_id, stream, revision, ids)
            }
            WaveAction::Undo => {
                store.undo(revision)?;
                store.wave_info(&asset_id)
            }
            WaveAction::Redo => {
                store.redo(revision)?;
                store.wave_info(&asset_id)
            }
        }
    })
    .await
}

#[tauri::command]
pub async fn timeline_read(
    path: PathBuf,
    asset_id: Option<String>,
) -> Result<crate::timeline::TimelineView> {
    task(move || Store::open(&path)?.timeline_read(asset_id.as_deref())).await
}

#[tauri::command]
pub async fn timeline_document(path: PathBuf) -> Result<Response> {
    task(move || {
        Store::open(&path)?
            .timeline_document_json()
            .map(Response::new)
    })
    .await
}

#[tauri::command]
pub async fn prepare_text_delete(
    path: PathBuf,
    selection: Vec<crate::live::TextDeleteSlice>,
) -> Result<crate::live::TextDeletePlan> {
    task(move || Store::open(&path)?.prepare_text_delete(selection)).await
}

#[tauri::command]
pub async fn timeline_changes(path: PathBuf, after: u64) -> Result<serde_json::Value> {
    task(move || Store::open(&path)?.manuscript_changes(after)).await
}

#[tauri::command]
pub async fn timeline_operation(path: PathBuf, id: String) -> Result<Option<serde_json::Value>> {
    task(move || Store::open(&path)?.manuscript_operation(&id, None)).await
}

#[tauri::command]
pub async fn apply_text_delete(
    path: PathBuf,
    plan: crate::live::TextDeletePlan,
    operation_id: String,
) -> Result<serde_json::Value> {
    task(move || {
        let identity = format!("desktop:{}", serde_json::to_string(&plan)?);
        Store::open(&path)?.apply_text_delete_once(plan, true, &operation_id, &identity)
    })
    .await
}

#[tauri::command]
pub async fn timeline_edit(
    path: PathBuf,
    revision: u64,
    command: crate::timeline::EditCommand,
) -> Result<crate::timeline::TimelineView> {
    task(move || Store::open(&path)?.timeline_desktop_edit(revision, command)).await
}

#[tauri::command]
pub async fn timeline_history(
    path: PathBuf,
    revision: u64,
    forward: bool,
    operation_id: String,
) -> Result<serde_json::Value> {
    task(move || {
        Store::open(&path)?.manuscript_history_once(revision, forward, true, &operation_id)
    })
    .await
}

#[tauri::command]
pub async fn timeline_compose(
    path: PathBuf,
    revision: u64,
    clips: Vec<crate::timeline::Clip>,
) -> Result<crate::timeline::TimelineView> {
    task(move || Store::open(&path)?.timeline_compose(revision, clips)).await
}

#[tauri::command]
pub async fn timeline_locate(
    path: PathBuf,
    asset_id: String,
    stream: usize,
    word_id: String,
) -> Result<crate::timeline::LocateView> {
    task(move || Store::open(&path)?.timeline_locate(&asset_id, stream, &word_id)).await
}

#[tauri::command]
pub async fn timeline_export(path: PathBuf, revision: u64, output: PathBuf) -> Result<u64> {
    task(move || Store::open(&path)?.timeline_render(revision, None, &output)).await
}

#[tauri::command]
pub fn wave_play_start(
    transport: tauri::State<'_, crate::playback::Transport>,
    path: PathBuf,
    asset_id: Option<String>,
    id: u64,
    request: crate::playback::PlayRequest,
    cache_events: tauri::ipc::Channel<Vec<crate::playback::CacheActivity>>,
) -> Result<()> {
    transport.start(id, path, asset_id, request, Some(cache_events))
}

#[tauri::command]
pub fn wave_play_status(
    transport: tauri::State<'_, crate::playback::Transport>,
    id: u64,
) -> Option<crate::playback::PlaybackStatus> {
    transport.status(id)
}

#[tauri::command]
pub fn wave_play_stop(
    transport: tauri::State<'_, crate::playback::Transport>,
    id: u64,
) -> Option<crate::playback::PlaybackStatus> {
    transport.stop(id)
}

#[tauri::command]
pub async fn wave_prepare(
    path: PathBuf,
    asset_id: String,
    stream: Option<usize>,
) -> Result<crate::pcm_cache::PreparedPcm> {
    task(move || Store::open(&path)?.wave_prepare(&asset_id, stream)).await
}

#[tauri::command]
pub async fn wave_cache_read(
    path: PathBuf,
    asset_id: Option<String>,
    audio_revision: u64,
    stream: Option<usize>,
    original: bool,
) -> Result<crate::wave::CacheView> {
    task(move || {
        let store = Store::open(&path)?;
        store.playback_cache_view(
            asset_id.as_deref(),
            &crate::playback::PlayRequest {
                revision: 0,
                audio_revision: Some(audio_revision),
                stream,
                original,
                start_us: 0,
                end_us: None,
            },
        )
    })
    .await
}

#[tauri::command]
pub async fn wave_clear_cache(window: tauri::Window, path: PathBuf) -> Result<u64> {
    task(move || Store::home_clear(&path, window.label())).await
}

#[tauri::command]
pub async fn wave_preview(
    path: PathBuf,
    asset_id: String,
    revision: u64,
    stream: Option<usize>,
    start_us: u64,
    end_us: u64,
) -> Result<Response> {
    task(move || {
        let folder =
            tempfile::tempdir().map_err(|error| Error::new("MEDIA_IO", error.to_string()))?;
        let file = folder.path().join("preview.wav");
        Store::open(&path)?.wave_render(
            &asset_id,
            revision,
            stream,
            Some((start_us, end_us)),
            &file,
        )?;
        Ok(Response::new(std::fs::read(file).map_err(|error| {
            Error::new("MEDIA_IO", error.to_string())
        })?))
    })
    .await
}

#[tauri::command]
pub async fn wave_export(
    path: PathBuf,
    asset_id: String,
    revision: u64,
    output: PathBuf,
) -> Result<()> {
    task(move || {
        Store::open(&path)?
            .wave_render(&asset_id, revision, None, None, &output)
            .map(|_| ())
    })
    .await
}
