use super::{
    error::{Error, Result},
    store::{Store, check_revision},
    track_documents::TRACK_DOCUMENTS,
};
use crate::media::{self, AlignmentStatus, Asset};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{collections::BTreeMap, path::Path, time::Duration};

impl Store {
    pub fn asset(&self, id: &str) -> Result<Asset> {
        self.snapshot()?
            .assets
            .into_iter()
            .find(|asset| asset.id == id)
            .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))
    }

    pub fn add_asset(&self, path: &Path, stream: Option<usize>) -> Result<Asset> {
        let path = path
            .canonicalize()
            .map_err(|error| Error::new("MEDIA_NOT_FOUND", format!("无法打开本地素材。{error}")))?;
        let media = media::probe(&path)?;
        if let Some(index) = stream
            && !media.tracks.iter().any(|track| track.stream_index == index)
        {
            return Err(Error::new(
                "UNKNOWN_AUDIO_TRACK",
                "指定流编号不是此素材的音轨。",
            ));
        }
        let registered_path = path.clone();
        let snapshot = self.write(|state| {
            let assets = &mut state.current.assets;
            if let Some(existing) = assets.iter().find(|asset| asset.path == path) {
                let primary = state
                    .current
                    .draft
                    .primary_streams
                    .get(&existing.id)
                    .copied()
                    .unwrap_or(existing.media.primary_stream_index);
                if stream.is_some_and(|index| index != primary) {
                    return Err(Error::new(
                        "ASSET_ALREADY_REGISTERED",
                        "素材已登记。请用 asset set-primary 更换主轨。",
                    ));
                }
                return Ok(false);
            }
            let mut media = media;
            if let Some(index) = stream {
                media.primary_stream_index = index;
            }
            assets.push(Asset {
                id: format!("asset-{}", assets.len() + 1),
                path,
                alignment_status: AlignmentStatus::Pending,
                aligned_streams: vec![],
                media,
            });
            Ok(true)
        })?;
        snapshot
            .assets
            .into_iter()
            .find(|asset| asset.path == registered_path)
            .ok_or_else(|| Error::new("PROJECT_IO", "素材登记没有返回记录。"))
    }

    pub fn set_asset_primary(&self, id: &str, stream: usize, base: Option<u64>) -> Result<Asset> {
        let snapshot = self.write(|state| {
            if let Some(revision) = base {
                check_revision(&state.current, revision)?;
            }
            let asset = state
                .current
                .assets
                .iter()
                .find(|asset| asset.id == id)
                .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))?;
            asset.track(stream)?;
            let current = state
                .current
                .draft
                .primary_streams
                .get(id)
                .copied()
                .unwrap_or(asset.media.primary_stream_index);
            if current == stream {
                return Ok(false);
            }
            if state
                .current
                .draft
                .source_sequences
                .get(id)
                .is_some_and(|edit| edit.mutes.iter().any(|mute| !mute.keep_streams.is_empty()))
            {
                return Err(Error::new(
                    "PRIMARY_IN_USE",
                    "先撤销依赖当前主轨的区间替换，再更换主轨。",
                ));
            }
            let mut next = state.current.draft.clone();
            next.primary_streams.insert(id.to_owned(), stream);
            state.apply(next);
            Ok(true)
        })?;
        snapshot
            .assets
            .into_iter()
            .find(|asset| asset.id == id)
            .ok_or_else(|| Error::new("ASSET_NOT_FOUND", "找不到指定素材。"))
    }

    pub fn import_assets(&self, source: &Store) -> Result<BTreeMap<String, String>> {
        let canonical = |path: &Path| {
            path.canonicalize()
                .map_err(|error| Error::new("PROJECT_IO", error.to_string()))
        };
        let source_path = canonical(&source.0)?;
        if source_path == canonical(&self.0)? {
            return Err(Error::new("SAME_PROJECT", "不能把项目导入自身。"));
        }
        let provenance = source_path
            .to_str()
            .ok_or_else(|| Error::new("PROJECT_IO", "项目路径必须是有效的 UTF-8。"))?;
        let mut source_connection =
            Connection::open_with_flags(&source.0, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        source_connection.busy_timeout(Duration::from_secs(3))?;
        let source_read = source_connection.transaction()?;
        let assets = Self::read(&source_read)?.current.with_routes().assets;
        if assets.is_empty() {
            return Err(Error::new(
                "NO_REGISTERED_ASSETS",
                "这个项目没有可迁移的多轨素材。",
            ));
        }
        let mut entries = Vec::with_capacity(assets.len());
        for asset in assets {
            let documents =
                asset
                    .aligned_streams
                    .iter()
                    .map(|stream| {
                        source_read.query_row(
                    "SELECT data FROM track_documents WHERE asset_id = ?1 AND stream = ?2",
                    params![asset.id, *stream as i64],
                    |row| row.get::<_, String>(0),
                ).map(|document| (*stream, document))
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?;
            entries.push((asset, documents));
        }
        source_read.commit()?;
        let mut ids = BTreeMap::new();
        self.write_transaction(|state, transaction| {
            transaction.execute_batch(TRACK_DOCUMENTS)?;
            transaction.execute_batch(
                "CREATE TABLE IF NOT EXISTS imported_assets (
                    source_path TEXT NOT NULL, source_id TEXT NOT NULL, target_id TEXT NOT NULL,
                    PRIMARY KEY (source_path, source_id)
                );"
            )?;
            let mut changed = false;
            let assets = &mut state.current.assets;
            for (mut asset, documents) in entries {
                let source_id = asset.id.clone();
                let existing = transaction.query_row(
                    "SELECT target_id FROM imported_assets WHERE source_path = ?1 AND source_id = ?2",
                    params![provenance, source_id],
                    |row| row.get::<_, String>(0),
                ).optional()?;
                if let Some(target_id) = existing {
                    ids.insert(source_id, target_id);
                    continue;
                }
                asset.id = format!("asset-{}", assets.len() + 1);
                for (stream, document) in documents {
                    transaction.execute(
                        "INSERT INTO track_documents VALUES (?1, ?2, ?3)",
                        params![asset.id, stream as i64, document],
                    )?;
                }
                transaction.execute(
                    "INSERT INTO imported_assets VALUES (?1, ?2, ?3)",
                    params![provenance, source_id, asset.id],
                )?;
                ids.insert(source_id, asset.id.clone());
                assets.push(asset);
                changed = true;
            }
            Ok(changed)
        })?;
        Ok(ids)
    }
}
