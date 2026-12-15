use crate::live::{Error, Result, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", rename_all_fields = "camelCase", tag = "op")]
pub enum Action {
    List,
    Create { name: String },
    Restore { id: i64, revision: u64 },
    Rename { id: i64, name: String },
    Delete { id: i64 },
}

#[tauri::command]
pub async fn project_snapshot(path: PathBuf, action: Action) -> Result<Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = Store::open(&path)?;
        Ok(match action {
            Action::List => serde_json::to_value(store.snapshot_list()?)?,
            Action::Create { name } => serde_json::to_value(store.snapshot_create(&name)?)?,
            Action::Restore { id, revision } => {
                let result = store.snapshot_restore(id, revision)?;
                json!({"revision":result.revision,"change":result.change})
            }
            Action::Rename { id, name } => {
                store.snapshot_rename(id, &name)?;
                json!({"id":id})
            }
            Action::Delete { id } => json!({"releasedBytes":store.snapshot_delete(id)?}),
        })
    })
    .await
    .map_err(|error| Error::new("PROJECT_IO", error.to_string()))?
}
