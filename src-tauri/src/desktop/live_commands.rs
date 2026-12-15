use crate::live::{Draft, Error, Mark, Result, Snapshot, Store};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
#[expect(
    clippy::large_enum_variant,
    reason = "preserve the inline legacy request and avoid a new allocation"
)]
pub enum Request {
    Since { change: u64 },
    Commit { revision: u64, draft: Draft },
    Approve { id: u64 },
    AddMark { mark: Mark },
    Undo { revision: u64 },
    Redo { revision: u64 },
}

#[tauri::command]
pub async fn live_action(path: PathBuf, request: Request) -> Result<Option<Snapshot>> {
    blocking(move || {
        let store = Store::open(&path)?;
        match request {
            Request::Since { change } => store.since(change),
            Request::Commit { revision, draft } => store.commit(revision, draft).map(Some),
            Request::Approve { id } => store.approve(id).map(Some),
            Request::AddMark { mark } => store.add_mark(mark).map(Some),
            Request::Undo { revision } => store.undo(revision).map(Some),
            Request::Redo { revision } => store.redo(revision).map(Some),
        }
    })
    .await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| Error::new("PROJECT_IO", error.to_string()))?
}
