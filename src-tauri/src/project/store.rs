use super::{
    error::{Error, Result},
    history::{self, HistoryMark},
    legacy::validate_seed,
    manuscript_changes,
    model::{Draft, ProjectData, Snapshot, Span},
};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Deserialize)]
struct LegacyState {
    current: Snapshot,
    #[serde(default)]
    undo: Vec<Draft>,
    #[serde(default)]
    redo: Vec<Draft>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct State {
    pub(super) current: Snapshot,
    #[serde(skip)]
    applied: Option<Draft>,
    #[serde(skip)]
    pub(super) added_marks: Vec<HistoryMark>,
    #[serde(skip)]
    pub(super) speech: Option<super::speech_delta::Change>,
}

pub struct Store(pub(super) PathBuf);

pub(super) const TIMELINE_SCHEMA: u32 = 2;

impl Store {
    pub fn create(path: &Path, data: ProjectData) -> Result<Self> {
        if path.exists() {
            let store = Self::open(path)?;
            store.snapshot()?;
            return Ok(store);
        }
        validate_seed(&data)?;
        Self::initialize(path, data)
    }

    pub fn create_empty(path: &Path) -> Result<Self> {
        if path.exists() {
            let store = Self::open(path)?;
            store.snapshot()?;
            return Ok(store);
        }
        Self::initialize(
            path,
            ProjectData {
                source: Span {
                    start: 0.0,
                    end: 0.0,
                },
                groups: vec![],
                clips: vec![],
                paragraph_starts: vec![],
                initial_draft: Draft {
                    primary_streams: BTreeMap::new(),
                    legacy_wave: BTreeMap::new(),
                    source_sequences: BTreeMap::new(),
                    main_sequence: None,
                    track_structure: BTreeMap::new(),
                    order: vec![],
                    deleted: vec![],
                    moved: vec![],
                    placements: BTreeMap::new(),
                },
                marks: vec![],
            },
        )
    }

    fn initialize(path: &Path, mut data: ProjectData) -> Result<Self> {
        let store = Self(path.to_owned());
        let mut connection = store.connect(true)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        data.initial_draft.migrate_timeline();
        transaction.execute_batch("CREATE TABLE IF NOT EXISTS project (id INTEGER PRIMARY KEY CHECK (id = 1), change_no INTEGER NOT NULL, state TEXT NOT NULL);")?;
        history::initialize(&transaction)?;
        let current = Snapshot {
            draft: data.initial_draft.clone(),
            data,
            assets: vec![],
            revision: 0,
            audio_revision: Some(0),
            change: 0,
            intents: vec![],
            can_undo: false,
            can_redo: false,
        };
        transaction.execute(
            "INSERT OR IGNORE INTO project VALUES (1, 0, ?1)",
            [serde_json::to_string(&State {
                current,
                applied: None,
                added_marks: vec![],
                speech: None,
            })?],
        )?;
        transaction.pragma_update(None, "user_version", TIMELINE_SCHEMA)?;
        transaction.commit()?;
        Ok(store)
    }

    pub fn open(path: &Path) -> Result<Self> {
        #[cfg(hatecut_manual_preview)]
        crate::manual_preview::project(path)?;
        if !path.is_file() {
            return Err(Error::new("PROJECT_NOT_FOUND", "找不到指定的协作项目。"));
        }
        let store = Self(path.to_owned());
        let mut connection = store.connect(false)?;
        let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > TIMELINE_SCHEMA {
            return Err(Error::new(
                "PROJECT_SCHEMA_UNSUPPORTED",
                "此工程需要更新的编辑器版本。",
            ));
        }
        if version < TIMELINE_SCHEMA {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current: u32 =
                transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
            if current < TIMELINE_SCHEMA {
                let json: String =
                    transaction
                        .query_row("SELECT state FROM project WHERE id=1", [], |row| row.get(0))?;
                let mut state: LegacyState = serde_json::from_str(&json)?;
                if current == 0 {
                    state.current.draft.migrate_timeline();
                    state.current.data.initial_draft.migrate_timeline();
                    for draft in state.undo.iter_mut().chain(&mut state.redo) {
                        draft.migrate_timeline();
                    }
                }
                history::migrate(&transaction, state.undo, state.redo)?;
                transaction.execute(
                    "UPDATE project SET state = ?1 WHERE id = 1",
                    [serde_json::to_string(&State {
                        current: state.current,
                        applied: None,
                        added_marks: vec![],
                        speech: None,
                    })?],
                )?;
                transaction.pragma_update(None, "user_version", TIMELINE_SCHEMA)?;
            }
            transaction.commit()?;
            connection.pragma_update(None, "journal_mode", "WAL")?;
        }
        Ok(store)
    }

    pub(super) fn connect(&self, create: bool) -> Result<Connection> {
        #[cfg(hatecut_manual_preview)]
        crate::manual_preview::project(&self.0)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | if create {
                OpenFlags::SQLITE_OPEN_CREATE
            } else {
                OpenFlags::empty()
            };
        let connection = Connection::open_with_flags(&self.0, flags)?;
        connection.busy_timeout(Duration::from_secs(3))?;
        Ok(connection)
    }

    pub(super) fn read(connection: &Connection) -> Result<State> {
        let json: String =
            connection.query_row("SELECT state FROM project WHERE id = 1", [], |row| {
                row.get(0)
            })?;
        Ok(serde_json::from_str(&json)?)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        Ok(Self::read(&self.connect(false)?)?.current.with_routes())
    }

    pub fn since(&self, change: u64) -> Result<Option<Snapshot>> {
        let connection = self.connect(false)?;
        let current: i64 =
            connection.query_row("SELECT change_no FROM project WHERE id = 1", [], |row| {
                row.get(0)
            })?;
        if u64::try_from(current).ok() == Some(change) {
            return Ok(None);
        }
        Ok(Some(Self::read(&connection)?.current.with_routes()))
    }

    pub(super) fn write(
        &self,
        change: impl FnOnce(&mut State) -> Result<bool>,
    ) -> Result<Snapshot> {
        self.write_transaction(|state, _| change(state))
    }

    pub(super) fn write_transaction(
        &self,
        change: impl FnOnce(&mut State, &Transaction<'_>) -> Result<bool>,
    ) -> Result<Snapshot> {
        self.write_as("shared", change)
    }

    pub(super) fn write_as(
        &self,
        actor: &str,
        change: impl FnOnce(&mut State, &Transaction<'_>) -> Result<bool>,
    ) -> Result<Snapshot> {
        self.write_edit(actor, false, None, change)
    }

    pub(super) fn write_main_edit(
        &self,
        actor: &str,
        operation: Option<(&str, &str)>,
        change: impl FnOnce(&mut State, &Transaction<'_>) -> Result<bool>,
    ) -> Result<Snapshot> {
        self.write_edit(actor, true, operation, change)
    }

    fn write_edit(
        &self,
        actor: &str,
        journal: bool,
        operation: Option<(&str, &str)>,
        change: impl FnOnce(&mut State, &Transaction<'_>) -> Result<bool>,
    ) -> Result<Snapshot> {
        #[cfg(feature = "editor-test-timing")]
        let started = crate::test_timing::enabled(&self.0).then(std::time::Instant::now);
        let mut connection = self.connect(false)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut state = Self::read(&transaction)?;
        if let Some((id, identity)) = operation
            && manuscript_changes::receipt(&transaction, id, Some(identity))?.is_some()
        {
            return Ok(state.current.with_routes());
        }
        let before = journal.then(|| state.current.clone().with_routes());
        let audio_revision = state.current.audio_revision();
        let asset_count = state.current.assets.len();
        state.current.audio_revision = Some(audio_revision);
        if change(&mut state, &transaction)? {
            if state.current.assets.len() != asset_count
                && state.current.audio_revision() == audio_revision
            {
                state.current.audio_revision = Some(audio_revision + 1);
            }
            state.current.change += 1;
            history::record(
                &transaction,
                actor,
                state.applied.take(),
                &state.current.draft,
                &state.added_marks,
            )?;
            (state.current.can_undo, state.current.can_redo) =
                history::availability(&transaction, false)?;
            if let Some(before) = before {
                manuscript_changes::record(&transaction, &before, &state.current, operation)?;
            } else if let Some(edit) = state.speech.take() {
                edit.record(&transaction, &state.current)?;
            }
            transaction.execute(
                "UPDATE project SET change_no = ?1, state = ?2 WHERE id = 1",
                params![state.current.change as i64, serde_json::to_string(&state)?],
            )?;
        }
        transaction.commit()?;
        #[cfg(feature = "editor-test-timing")]
        if let Some(start) = started {
            crate::test_timing::record(
                &self.0,
                "sqlite_transaction",
                start.elapsed().as_secs_f64() * 1000.0,
                Some(state.current.revision),
            );
        }
        Ok(state.current.with_routes())
    }

    pub fn undo(&self, revision: u64) -> Result<Snapshot> {
        self.travel(revision, false, false, None)
    }
    pub fn redo(&self, revision: u64) -> Result<Snapshot> {
        self.travel(revision, true, false, None)
    }

    #[cfg(test)]
    pub(crate) fn timeline_desktop_travel(&self, revision: u64, forward: bool) -> Result<Snapshot> {
        self.travel(revision, forward, true, None)
    }

    pub fn manuscript_history_once(
        &self,
        revision: u64,
        forward: bool,
        desktop: bool,
        id: &str,
    ) -> Result<serde_json::Value> {
        let identity = format!("history:{desktop}:{revision}:{forward}");
        self.travel(revision, forward, desktop, Some((id, &identity)))?;
        self.manuscript_operation(id, Some(&identity))?
            .ok_or_else(|| Error::new("NO_HISTORY", "没有可撤销或重做的操作。"))
    }

    fn travel(
        &self,
        revision: u64,
        forward: bool,
        desktop: bool,
        operation: Option<(&str, &str)>,
    ) -> Result<Snapshot> {
        self.write_main_edit("history", operation, |state, transaction| {
            if !desktop || revision > state.current.revision {
                check_revision(&state.current, revision)?;
            }
            history::travel(
                transaction,
                &mut state.current,
                forward,
                desktop,
                |asset, stream| Self::read_track_document(transaction, asset, stream),
                |asset, stream, document| {
                    transaction.execute(
                        "UPDATE track_documents SET data=?1 WHERE asset_id=?2 AND stream=?3",
                        params![serde_json::to_string(document)?, asset, stream as i64],
                    )?;
                    Ok(())
                },
            )
        })
    }
}

impl State {
    pub(super) fn apply(&mut self, draft: Draft) {
        self.applied = Some(self.current.replace_draft(draft));
    }
}

pub(super) fn check_revision(state: &Snapshot, revision: u64) -> Result<()> {
    if state.revision != revision {
        return Err(Error {
            code: "VERSION_CONFLICT",
            message: "序列已更新。请读取最新版本后重试。".into(),
            current_revision: Some(state.revision),
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
