//! Durable, compressed checkpoints independent of the undo and playback caches.
use super::{
    agent_progress, manuscript_changes,
    store::{Store, check_revision},
    track_documents::TRACK_DOCUMENTS,
};
use crate::{
    live::{Error, Result, Snapshot},
    media::TrackDocument,
};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS project_snapshots (
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, created_ms INTEGER NOT NULL,
    revision INTEGER NOT NULL, change_no INTEGER NOT NULL, added_bytes INTEGER NOT NULL,
    duration_frames INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS snapshot_blobs (hash BLOB PRIMARY KEY, payload BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS snapshot_parts (
    snapshot INTEGER NOT NULL, key TEXT NOT NULL, hash BLOB NOT NULL,
    PRIMARY KEY(snapshot,key)
);
CREATE TABLE IF NOT EXISTS snapshot_processing (
    snapshot INTEGER PRIMARY KEY, transcription INTEGER NOT NULL, alignment INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS snapshot_parts_by_hash ON snapshot_parts(hash);
CREATE TABLE IF NOT EXISTS snapshot_lineage (snapshot INTEGER PRIMARY KEY, parent INTEGER);
CREATE TABLE IF NOT EXISTS snapshot_head (id INTEGER PRIMARY KEY, snapshot INTEGER NOT NULL, change_no INTEGER NOT NULL);
";
const WORD_WINDOW_US: i64 = 60_000_000;

const SIDE_TABLES: &[(&str, &[&str])] = &[
    (
        "speech_chunks",
        &[
            "id", "asset", "stream", "start_us", "end_us", "source", "cues", "status", "error",
            "model",
        ],
    ),
    ("speech_asr_windows", &["chunk", "version"]),
    ("speech_asr_conflicts", &["chunk", "cue", "candidate"]),
    ("speech_cue_failures", &["chunk", "cue", "code", "reason"]),
    (
        "speech_seam_checks",
        &["chunk", "cue", "candidate", "model"],
    ),
    ("speech_review_decisions", &["chunk", "cue", "decision"]),
    ("speech_pauses", &["asset", "stream"]),
    ("reference_transcripts", &["asset", "stream", "text"]),
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSnapshot {
    id: i64,
    name: String,
    created_ms: i64,
    revision: u64,
    change: u64,
    added_bytes: u64,
    duration_frames: u64,
    transcription_pending: usize,
    alignment_pending: usize,
    parent_id: Option<i64>,
    lineage_known: bool,
    active: bool,
}

#[derive(Serialize, Deserialize)]
struct TrackPart {
    asset: String,
    stream: usize,
    document: TrackDocument,
}

struct Captured {
    revision: u64,
    change: u64,
    duration_frames: u64,
    parts: BTreeMap<String, Vec<u8>>,
}

fn invalid(message: impl ToString) -> Error {
    Error::new("SNAPSHOT_INVALID", message.to_string())
}

fn exists(db: &Connection, table: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [table],
        |row| row.get(0),
    )?)
}

fn add(parts: &mut BTreeMap<String, Vec<u8>>, key: String, content: impl Serialize) -> Result<()> {
    parts.insert(key, serde_json::to_vec(&content)?);
    Ok(())
}

fn capture(db: &Connection, path: &Path) -> Result<Captured> {
    let mut snapshot = Store::read(db)?.current;
    let revision = snapshot.revision;
    let change = snapshot.change;
    let duration_frames = snapshot
        .draft
        .project_sequence(&snapshot.assets)?
        .frame_count();
    snapshot.revision = 0;
    snapshot.change = 0;
    snapshot.audio_revision = None;
    snapshot.can_undo = false;
    snapshot.can_redo = false;
    snapshot.intents.clear();
    let mut parts = BTreeMap::new();
    add(&mut parts, "project".into(), snapshot)?;
    if let Some(progress) = agent_progress::read(db, path, revision, change)? {
        parts.insert(agent_progress::PART.into(), progress);
    }
    if exists(db, "manuscript_operations")? {
        let mut query =
            db.prepare("SELECT id,identity,receipt FROM manuscript_operations ORDER BY id")?;
        let operations = query
            .query_map([], |row| {
                Ok(OperationReceipt {
                    id: row.get(0)?,
                    identity: row.get(1)?,
                    receipt: row.get(2)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if !operations.is_empty() {
            add(&mut parts, "agent:operations".into(), operations)?;
        }
    }

    if exists(db, "track_documents")? {
        let mut query = db
            .prepare("SELECT asset_id,stream,data FROM track_documents ORDER BY asset_id,stream")?;
        let rows = query.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)? as usize,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (asset, stream, data) = row?;
            let mut document: TrackDocument = serde_json::from_str(&data)?;
            let mut windows = BTreeMap::<i64, Vec<_>>::new();
            for word in std::mem::take(&mut document.words) {
                windows
                    .entry(word.start_us.div_euclid(WORD_WINDOW_US))
                    .or_default()
                    .push(word);
            }
            let prefix = format!("track:{}", serde_json::to_string(&(&asset, stream))?);
            add(
                &mut parts,
                format!("{prefix}:metadata"),
                TrackPart {
                    asset,
                    stream,
                    document,
                },
            )?;
            for (window, words) in windows {
                add(&mut parts, format!("{prefix}:words:{window}"), words)?;
            }
        }
    }

    for &(table, columns) in SIDE_TABLES {
        if exists(db, table)? {
            let columns = columns.join(",");
            let mut query = db.prepare(&format!(
                "SELECT json_array({columns}) FROM {table} ORDER BY rowid"
            ))?;
            let mut rows = query.query([])?;
            let mut group = Vec::new();
            let mut index = 0;
            while let Some(row) = rows.next()? {
                group.push(serde_json::from_str::<Value>(&row.get::<_, String>(0)?)?);
                if group.len() == 128 {
                    add(
                        &mut parts,
                        format!("sql:{table}:{index:010}"),
                        std::mem::take(&mut group),
                    )?;
                    index += 1;
                }
            }
            if !group.is_empty() {
                add(&mut parts, format!("sql:{table}:{index:010}"), group)?;
            }
        }
    }
    Ok(Captured {
        revision,
        change,
        duration_frames,
        parts,
    })
}

struct Packed {
    revision: u64,
    change: u64,
    duration_frames: u64,
    parts: Vec<(String, [u8; 32], Vec<u8>)>,
    transcription_pending: usize,
    alignment_pending: usize,
}

impl Captured {
    fn pack(self) -> Result<Packed> {
        let mut parts = Vec::with_capacity(self.parts.len());
        let mut transcription_pending = 0;
        let mut alignment_pending = 0;
        for (key, mut data) in self.parts {
            // In-flight work resumes from a saved boundary.
            if key.starts_with("sql:speech_chunks:") {
                let mut rows: Vec<Vec<Value>> = serde_json::from_slice(&data)?;
                for row in &mut rows {
                    if row[7] == "running" {
                        row[7] = "queued".into();
                    }
                    if row[7] == "queued" || row[7] == "cancelled" {
                        if row[6] == "[]" {
                            transcription_pending += 1;
                        } else if row[6].as_str().is_some_and(|cues| cues.starts_with('[')) {
                            alignment_pending += 1;
                        }
                    }
                }
                data = serde_json::to_vec(&rows)?;
            }
            let hash = Sha256::digest(&data).into();
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(&data).map_err(invalid)?;
            parts.push((key, hash, encoder.finish().map_err(invalid)?));
        }
        Ok(Packed {
            revision: self.revision,
            change: self.change,
            duration_frames: self.duration_frames,
            parts,
            transcription_pending,
            alignment_pending,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct OperationReceipt {
    id: String,
    identity: Vec<u8>,
    receipt: String,
}

#[derive(PartialEq, Eq)]
struct Head {
    snapshot: i64,
    change: u64,
}

fn head(db: &Connection) -> Result<Option<Head>> {
    if !exists(db, "snapshot_head")? {
        return Ok(None);
    }
    Ok(db
        .query_row(
            "SELECT snapshot,change_no FROM snapshot_head WHERE id=1",
            [],
            |row| {
                Ok(Head {
                    snapshot: row.get(0)?,
                    change: row.get::<_, i64>(1)? as u64,
                })
            },
        )
        .optional()?)
}

fn set_head(db: &Connection, snapshot: i64, change: u64) -> Result<()> {
    db.execute_batch(SCHEMA)?;
    db.execute(
        "INSERT INTO snapshot_head VALUES (1,?1,?2) ON CONFLICT(id) DO UPDATE SET snapshot=excluded.snapshot,change_no=excluded.change_no",
        params![snapshot, change as i64],
    )?;
    Ok(())
}

impl Packed {
    fn progress_hash(&self) -> Option<&[u8]> {
        self.parts
            .iter()
            .find(|(key, _, _)| key == agent_progress::PART)
            .map(|(_, hash, _)| hash.as_slice())
    }
}

fn unchanged(db: &Connection, current: Option<&Head>, pack: &Packed) -> Result<bool> {
    let Some(current) = current.filter(|head| head.change == pack.change) else {
        return Ok(false);
    };
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM project_snapshots WHERE id=?1)",
        [current.snapshot],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(false);
    }
    let hash = db
        .query_row(
            "SELECT hash FROM snapshot_parts WHERE snapshot=?1 AND key=?2",
            params![current.snapshot, agent_progress::PART],
            |row| row.get::<_, Vec<u8>>(0),
        )
        .optional()?;
    Ok(hash.as_deref() == pack.progress_hash())
}

fn save(
    db: &Connection,
    name: &str,
    pack: Packed,
    parent_id: Option<i64>,
) -> Result<ProjectSnapshot> {
    db.execute_batch(SCHEMA)?;
    let created_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    db.execute("INSERT INTO project_snapshots(name,created_ms,revision,change_no,added_bytes,duration_frames) VALUES (?1,?2,?3,?4,0,?5)",
        params![name, created_ms, pack.revision as i64, pack.change as i64, pack.duration_frames as i64])?;
    let id = db.last_insert_rowid();
    db.execute(
        "INSERT INTO snapshot_lineage VALUES (?1,?2)",
        params![id, parent_id],
    )?;
    db.execute(
        "INSERT INTO snapshot_processing VALUES (?1,?2,?3)",
        params![
            id,
            pack.transcription_pending as i64,
            pack.alignment_pending as i64
        ],
    )?;
    let mut added_bytes = 0;
    let mut put = db.prepare("INSERT OR IGNORE INTO snapshot_blobs VALUES (?1,?2)")?;
    let mut attach = db.prepare("INSERT INTO snapshot_parts VALUES (?1,?2,?3)")?;
    for (key, hash, data) in pack.parts {
        added_bytes += put.execute(params![&hash[..], data])? as u64 * data.len() as u64;
        attach.execute(params![id, key, &hash[..]])?;
    }
    db.execute(
        "UPDATE project_snapshots SET added_bytes=?2 WHERE id=?1",
        params![id, added_bytes as i64],
    )?;
    Ok(ProjectSnapshot {
        id,
        name: name.into(),
        created_ms,
        revision: pack.revision,
        change: pack.change,
        added_bytes,
        duration_frames: pack.duration_frames,
        transcription_pending: pack.transcription_pending,
        alignment_pending: pack.alignment_pending,
        parent_id,
        lineage_known: true,
        active: false,
    })
}

fn load(db: &Connection, id: i64) -> Result<BTreeMap<String, Vec<u8>>> {
    if !exists(db, "project_snapshots")? {
        return Err(Error::new("SNAPSHOT_NOT_FOUND", "找不到此快照。"));
    }
    let mut query = db.prepare("SELECT p.key,b.payload FROM snapshot_parts p JOIN snapshot_blobs b USING(hash) WHERE p.snapshot=?1 ORDER BY p.key")?;
    let rows = query.query_map([id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
    })?;
    let mut parts = BTreeMap::new();
    for row in rows {
        let (key, compressed) = row?;
        let mut bytes = Vec::new();
        ZlibDecoder::new(compressed.as_slice())
            .read_to_end(&mut bytes)
            .map_err(invalid)?;
        parts.insert(key, bytes);
    }
    if !parts.contains_key("project") {
        return Err(Error::new("SNAPSHOT_NOT_FOUND", "找不到此快照。"));
    }
    Ok(parts)
}

fn restore_records(db: &Connection, parts: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    db.execute_batch(TRACK_DOCUMENTS)?;
    db.execute("DELETE FROM track_documents", [])?;
    for (key, data) in parts
        .iter()
        .filter(|(key, _)| key.starts_with("track:") && key.ends_with(":metadata"))
    {
        let mut track: TrackPart = serde_json::from_slice(data)?;
        let prefix = key.strip_suffix("metadata").unwrap().to_owned() + "words:";
        let mut windows = BTreeMap::<i64, Vec<_>>::new();
        for (key, bytes) in parts.range(prefix.clone()..) {
            let Some(window) = key.strip_prefix(&prefix) else {
                break;
            };
            windows.insert(
                window.parse().map_err(invalid)?,
                serde_json::from_slice::<Vec<crate::media::Word>>(bytes)?,
            );
        }
        track.document.words = windows.into_values().flatten().collect();
        db.execute(
            "INSERT INTO track_documents VALUES (?1,?2,?3)",
            params![
                track.asset,
                track.stream as i64,
                serde_json::to_string(&track.document)?
            ],
        )?;
    }

    super::speech_jobs::initialize(db)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS reference_transcripts (asset TEXT, stream INTEGER, text TEXT NOT NULL, PRIMARY KEY(asset,stream));")?;
    for &(table, columns) in SIDE_TABLES {
        db.execute(&format!("DELETE FROM {table}"), [])?;
        let fields = (0..columns.len())
            .map(|n| format!("json_extract(value,'$[{n}]')"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "INSERT INTO {table} ({}) SELECT {fields} FROM json_each(?1)",
            columns.join(",")
        );
        let mut insert = db.prepare(&sql)?;
        let prefix = format!("sql:{table}:");
        for (key, bytes) in parts.range(prefix.clone()..) {
            if !key.starts_with(&prefix) {
                break;
            }
            let json = std::str::from_utf8(bytes).map_err(invalid)?;
            insert.execute([json])?;
        }
    }
    db.execute_batch("DELETE FROM speech_alignment_activity; DELETE FROM speech_focus; DELETE FROM speech_priority;
        INSERT OR IGNORE INTO speech_pauses SELECT DISTINCT asset,stream FROM speech_chunks WHERE status='queued';
        INSERT INTO speech_generation VALUES (1,1) ON CONFLICT(id) DO UPDATE SET value=value+1;")?;
    Ok(())
}

fn validate_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(invalid("请输入 1 至 120 字的快照名称。"));
    }
    Ok(name)
}

fn check_capture(
    db: &Connection,
    path: &Path,
    pack: &Packed,
    expected: Option<&Head>,
) -> Result<()> {
    let state = Store::read(db)?.current;
    let progress = agent_progress::read(db, path, state.revision, state.change)?;
    let hash = progress.as_deref().map(Sha256::digest);
    if state.change != pack.change
        || head(db)?.as_ref() != expected
        || hash.as_ref().map(|hash| hash.as_slice()) != pack.progress_hash()
    {
        return Err(Error::new(
            "STALE_TEXT_RANGE",
            "工程或 Agent 进度已更新，请重试版本操作。",
        ));
    }
    Ok(())
}

fn restore_receipts(db: &Connection, parts: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    if exists(db, "manuscript_changes")? || parts.contains_key("agent:operations") {
        manuscript_changes::initialize(db)?;
        db.execute_batch("DELETE FROM manuscript_changes; DELETE FROM manuscript_operations;")?;
        if let Some(bytes) = parts.get("agent:operations") {
            let operations: Vec<OperationReceipt> = serde_json::from_slice(bytes)?;
            let mut insert = db.prepare("INSERT INTO manuscript_operations VALUES(?1,?2,?3)")?;
            for operation in operations {
                insert.execute(params![operation.id, operation.identity, operation.receipt])?;
            }
        }
    }
    Ok(())
}

impl Store {
    pub fn snapshot_list(&self) -> Result<Vec<ProjectSnapshot>> {
        let db = self.connect(false)?;
        if !exists(&db, "project_snapshots")? {
            return Ok(Vec::new());
        }
        let progress = if exists(&db, "snapshot_processing")? {
            "SELECT snapshot,transcription,alignment FROM snapshot_processing"
        } else {
            "SELECT NULL AS snapshot,0 AS transcription,0 AS alignment WHERE 0"
        };
        let lineage = if exists(&db, "snapshot_lineage")? {
            "SELECT snapshot,parent FROM snapshot_lineage"
        } else {
            "SELECT NULL AS snapshot,NULL AS parent WHERE 0"
        };
        let active = head(&db)?.map(|head| head.snapshot);
        let mut query = db.prepare(&format!(
            "WITH progress AS ({progress}), lineage AS ({lineage})
            SELECT id,name,created_ms,revision,change_no,added_bytes,duration_frames,
                   COALESCE(transcription,0),COALESCE(alignment,0),parent,lineage.snapshot IS NOT NULL
            FROM project_snapshots LEFT JOIN progress ON id=progress.snapshot
            LEFT JOIN lineage ON id=lineage.snapshot ORDER BY id DESC"
        ))?;
        let rows = query.query_map([], |row| {
            Ok(ProjectSnapshot {
                id: row.get(0)?,
                name: row.get(1)?,
                created_ms: row.get(2)?,
                revision: row.get::<_, i64>(3)? as u64,
                change: row.get::<_, i64>(4)? as u64,
                added_bytes: row.get::<_, i64>(5)? as u64,
                duration_frames: row.get::<_, i64>(6)? as u64,
                transcription_pending: row.get::<_, i64>(7)? as usize,
                alignment_pending: row.get::<_, i64>(8)? as usize,
                parent_id: row.get(9)?,
                lineage_known: row.get(10)?,
                active: active == Some(row.get(0)?),
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn snapshot_create(&self, name: &str) -> Result<ProjectSnapshot> {
        let name = validate_name(name)?;
        let mut db = self.connect(false)?;
        let read = db.transaction()?;
        let captured = capture(&read, &self.0)?;
        let parent = head(&read)?;
        read.commit()?;
        let pack = captured.pack()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        check_capture(&tx, &self.0, &pack, parent.as_ref())?;
        let mut checkpoint = save(&tx, name, pack, parent.map(|head| head.snapshot))?;
        set_head(&tx, checkpoint.id, checkpoint.change)?;
        tx.commit()?;
        checkpoint.active = true;
        Ok(checkpoint)
    }

    pub fn snapshot_rename(&self, id: i64, name: &str) -> Result<()> {
        let name = validate_name(name)?;
        let db = self.connect(false)?;
        if !exists(&db, "project_snapshots")?
            || db.execute(
                "UPDATE project_snapshots SET name=?2 WHERE id=?1",
                params![id, name],
            )? == 0
        {
            return Err(Error::new("SNAPSHOT_NOT_FOUND", "找不到此快照。"));
        }
        Ok(())
    }

    pub fn snapshot_restore(&self, id: i64, revision: u64) -> Result<Snapshot> {
        let mut db = self.connect(false)?;
        let read = db.transaction()?;
        let parts = load(&read, id)?;
        let prior = capture(&read, &self.0)?;
        let active = head(&read)?;
        read.commit()?;
        let previous = prior.pack()?;
        let saved: Snapshot = serde_json::from_slice(&parts["project"])?;
        let restored = self.write_transaction(|state, tx| {
            check_revision(&state.current, revision)?;
            check_capture(tx, &self.0, &previous, active.as_ref())?;
            let name: Option<String> = tx
                .query_row(
                    "SELECT name FROM project_snapshots WHERE id=?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            let name = name.ok_or_else(|| Error::new("SNAPSHOT_NOT_FOUND", "找不到此快照。"))?;
            if unchanged(tx, active.as_ref(), &previous)? {
                if active.as_ref().is_some_and(|head| head.snapshot == id) {
                    return Ok(false);
                }
            } else {
                save(
                    tx,
                    &format!("恢复前 · {name}"),
                    previous,
                    active.map(|head| head.snapshot),
                )?;
            }
            let audio_revision = state.current.audio_revision();
            let sources_changed = state
                .current
                .assets
                .iter()
                .map(|a| (&a.id, &a.path))
                .ne(saved.assets.iter().map(|a| (&a.id, &a.path)));
            state.current.replace_draft(saved.draft);
            if sources_changed && state.current.audio_revision() == audio_revision {
                state.current.audio_revision = Some(audio_revision + 1);
            }
            state.current.data = saved.data;
            state.current.assets = saved.assets;
            state.current.intents.clear();
            restore_records(tx, &parts)?;
            tx.execute("DELETE FROM edit_history", [])?;
            restore_receipts(tx, &parts)?;
            agent_progress::write(tx, parts.get(agent_progress::PART).map(Vec::as_slice))?;
            set_head(tx, id, state.current.change + 1)?;
            Ok(true)
        })?;
        let _ = crate::agent::refresh_progress_export(&self.0);
        Ok(restored)
    }

    pub fn snapshot_delete(&self, id: i64) -> Result<u64> {
        let mut db = self.connect(false)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !exists(&tx, "project_snapshots")?
            || tx.execute("DELETE FROM project_snapshots WHERE id=?1", [id])? == 0
        {
            return Err(Error::new("SNAPSHOT_NOT_FOUND", "找不到此快照。"));
        }
        tx.execute("DELETE FROM snapshot_parts WHERE snapshot=?1", [id])?;
        if exists(&tx, "snapshot_lineage")? {
            tx.execute("DELETE FROM snapshot_lineage WHERE snapshot=?1", [id])?;
        }
        if exists(&tx, "snapshot_processing")? {
            tx.execute("DELETE FROM snapshot_processing WHERE snapshot=?1", [id])?;
        }
        let freed: i64 = tx.query_row(
            "SELECT COALESCE(SUM(length(payload)),0) FROM snapshot_blobs b
            WHERE NOT EXISTS(SELECT 1 FROM snapshot_parts p WHERE p.hash=b.hash)",
            [],
            |row| row.get(0),
        )?;
        tx.execute("DELETE FROM snapshot_blobs AS b WHERE NOT EXISTS(SELECT 1 FROM snapshot_parts p WHERE p.hash=b.hash)", [])?;
        tx.commit()?;
        Ok(freed as u64)
    }
}
