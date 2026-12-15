use crate::{
    live::{Error, Result},
    media::ffmpeg::extract_audio,
};
use std::{
    collections::HashMap,
    io::Write,
    sync::{Arc, Mutex},
};
use tauri::ipc::{InvokeBody, Request, Response};
use tempfile::NamedTempFile;

const CHUNK_SIZE: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub struct Uploads(Arc<Mutex<HashMap<String, NamedTempFile>>>);

fn io_error(error: std::io::Error) -> Error {
    Error::new("MEDIA_IO", error.to_string())
}

#[tauri::command]
pub fn mkv_start(state: tauri::State<'_, Uploads>) -> Result<String> {
    let file = NamedTempFile::new().map_err(io_error)?;
    let id = file
        .path()
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    state.0.lock().unwrap().insert(id.clone(), file);
    Ok(id)
}

#[tauri::command]
pub fn mkv_chunk(state: tauri::State<'_, Uploads>, request: Request<'_>) -> Result<()> {
    let id = request
        .headers()
        .get("x-media-upload")
        .and_then(|value| value.to_str().ok());
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(Error::new("MEDIA_UPLOAD", "未收到 MKV 文件数据。"));
    };
    if bytes.is_empty() || bytes.len() > CHUNK_SIZE {
        return Err(Error::new("MEDIA_UPLOAD", "MKV 文件数据分块无效。"));
    }
    let mut uploads = state.0.lock().unwrap();
    let file = id
        .and_then(|id| uploads.get_mut(id))
        .ok_or_else(|| Error::new("MEDIA_UPLOAD", "MKV 临时任务已失效，请重新导入。"))?;
    file.write_all(bytes).map_err(io_error)
}

#[tauri::command]
pub fn mkv_cancel(state: tauri::State<'_, Uploads>, id: String) {
    state.0.lock().unwrap().remove(&id);
}

#[tauri::command]
pub async fn mkv_finish(state: tauri::State<'_, Uploads>, id: String) -> Result<Response> {
    let file = state
        .0
        .lock()
        .unwrap()
        .remove(&id)
        .ok_or_else(|| Error::new("MEDIA_UPLOAD", "MKV 临时任务已失效，请重新导入。"))?;
    tauri::async_runtime::spawn_blocking(move || extract_audio(file.path()).map(Response::new))
        .await
        .map_err(|error| Error::new("MEDIA_IO", error.to_string()))?
}
