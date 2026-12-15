//! Project-scoped progress captured with the same transaction as a version.
use super::store::Store;
use crate::live::{Error, Result};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use std::path::Path;

pub(super) const PART: &str = "agent:progress";

pub(super) fn read(
    db: &Connection,
    path: &Path,
    revision: u64,
    change: u64,
) -> Result<Option<Vec<u8>>> {
    let installed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='agent_progress')",
        [],
        |row| row.get(0),
    )?;
    if installed {
        let managed = db
            .query_row("SELECT payload FROM agent_progress WHERE id=1", [], |row| {
                row.get::<_, Option<Vec<u8>>>(0)
            })
            .optional()?;
        if let Some(managed) = managed {
            return Ok(managed);
        }
    }
    Ok(crate::agent::legacy_progress(path).filter(|bytes| {
        serde_json::from_slice::<Value>(bytes).is_ok_and(|notes| matches(&notes, revision, change))
    }))
}

pub(super) fn write(db: &Connection, bytes: Option<&[u8]>) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS agent_progress (id INTEGER PRIMARY KEY, payload BLOB);",
    )?;
    db.execute(
        "INSERT INTO agent_progress VALUES (1,?1) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
        [bytes],
    )?;
    Ok(())
}

fn matches(notes: &Value, revision: u64, change: u64) -> bool {
    notes["revision"] == revision && notes["change"] == change
}

impl Store {
    pub(crate) fn agent_progress(&self, input: Option<Value>) -> Result<(Option<Value>, bool)> {
        let mut db = self.connect(false)?;
        let transaction = db.transaction_with_behavior(if input.is_some() {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        })?;
        let state = Self::read(&transaction)?.current;
        let notes = if let Some(notes) = input {
            if !matches(&notes, state.revision, state.change) {
                return Err(Error::new(
                    "STALE_TEXT_RANGE",
                    "请按最新文稿核实后再更新剪辑进度。",
                ));
            }
            write(&transaction, Some(&serde_json::to_vec(&notes)?))?;
            Some(notes)
        } else {
            read(&transaction, &self.0, state.revision, state.change)?
                .map(|bytes| serde_json::from_slice(&bytes))
                .transpose()?
        };
        let stale = notes
            .as_ref()
            .is_some_and(|notes| !matches(notes, state.revision, state.change));
        transaction.commit()?;
        Ok((notes, stale))
    }
}
