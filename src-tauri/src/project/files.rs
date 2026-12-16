use super::{
    error::{Error, Result},
    store::Store,
};
use crate::{media, pcm_cache, timeline::EditCommand};
use rusqlite::{Connection, OptionalExtension, backup::Backup, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) fn io(error: std::io::Error) -> Error {
    Error::new("PROJECT_IO", error.to_string())
}

pub(crate) fn is_project_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["podedit", "sqlite", "sqlite3", "db"]
                .iter()
                .any(|expected| ext.eq_ignore_ascii_case(expected))
        })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFiles {
    pub title: Option<String>,
    pub cache_path: PathBuf,
    pub cache_bytes: u64,
    pub cache_available: bool,
    pub retain_playback: bool,
    pub missing_media: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportMedia {
    pub input: PathBuf,
    pub subtitle: Option<PathBuf>,
    pub stream: Option<usize>,
}

impl Store {
    pub fn create_project_in(
        parent: &Path,
        title: &str,
        items: Vec<ImportMedia>,
        append: bool,
    ) -> Result<PathBuf> {
        Self::create_with_cache(parent, title, items, append, false, None)
    }

    pub(crate) fn create_with_cache(
        parent: &Path,
        title: &str,
        items: Vec<ImportMedia>,
        append: bool,
        retain: bool,
        cache_budget_mib: Option<u32>,
    ) -> Result<PathBuf> {
        let budget = super::retention::budget_mib(cache_budget_mib)?;
        let title = title.trim();
        let name = title.replace(['/', '\\', ':'], "-");
        // Leave room for the database extension and adjacent PCM cache name.
        if name.is_empty()
            || matches!(name.as_str(), "." | "..")
            || title.chars().count() > 180
            || name.len() + ".podedit.pcm-cache".len() > 255
            || title.chars().any(char::is_control)
        {
            return Err(Error::new(
                "INVALID_PROJECT_NAME",
                "请使用有效的项目名称，或缩短名称后重试。",
            ));
        }
        let folder = std::path::absolute(parent).map_err(io)?.join(&name);
        #[cfg(hatecut_manual_preview)]
        crate::manual_preview::project(&folder)?;
        fs::create_dir(&folder).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::new(
                    "PROJECT_FOLDER_EXISTS",
                    format!("保存位置已有「{name}」，请更改项目名称或选择其他目录。"),
                )
            } else {
                io(error)
            }
        })?;
        let result = (|| {
            // Stage import in this project folder. Publish only after all inputs succeed.
            let stage = tempfile::tempdir_in(&folder).map_err(io)?;
            let store = Self::create_empty(&stage.path().join("new.podedit"))?;
            store.rename_project(title)?;
            store.ingest_media(items, append)?;
            store.set_initial_cache(retain, budget)?;
            let output = folder.join(format!("{name}.podedit"));
            store.save_copy(&output, Some(&folder))?;
            Ok(output)
        })();
        if result.is_err() {
            // Never recursively delete: another process might have added a file.
            let _ = fs::remove_dir(&folder);
        }
        result
    }

    pub fn project_files(&self) -> Result<ProjectFiles> {
        let cache_path = pcm_cache::directory(&self.0);
        let missing_media = self
            .snapshot()?
            .assets
            .into_iter()
            .map(|asset| asset.path)
            .filter(|path| !path.is_file())
            .collect();
        let db = self.connect(false)?;
        let has_title: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='project_title')",
            [],
            |row| row.get(0),
        )?;
        let title = if has_title {
            db.query_row("SELECT name FROM project_title WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()?
        } else {
            None
        };
        Ok(ProjectFiles {
            title,
            cache_bytes: pcm_cache::size(&cache_path)?,
            cache_available: cache_path.is_dir(),
            retain_playback: self.retain_playback()?,
            cache_path,
            missing_media,
        })
    }

    pub fn rename_project(&self, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 180 {
            return Err(Error::new(
                "INVALID_PROJECT_NAME",
                "请输入 1 至 180 个字符的项目名称。",
            ));
        }
        self.write_transaction(|_, tx| {
            tx.execute_batch("CREATE TABLE IF NOT EXISTS project_title (id INTEGER PRIMARY KEY CHECK (id=1), name TEXT NOT NULL);")?;
            Ok(tx.execute("INSERT INTO project_title VALUES (1,?1) ON CONFLICT(id) DO UPDATE SET name=excluded.name WHERE project_title.name!=excluded.name", [name])? > 0)
        })?;
        Ok(())
    }

    pub fn save_project_as(&self, output: &Path) -> Result<()> {
        self.save_copy(output, None)
    }

    pub(super) fn save_copy(&self, output: &Path, owner: Option<&Path>) -> Result<()> {
        #[cfg(hatecut_manual_preview)]
        crate::manual_preview::project(output)?;
        if !output
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("podedit"))
        {
            return Err(Error::new(
                "INVALID_PROJECT_EXTENSION",
                "请选择 .podedit 项目文件。",
            ));
        }
        let parent = output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temporary = tempfile::NamedTempFile::new_in(parent).map_err(io)?;
        {
            let from = self.connect(false)?;
            let mut destination = Connection::open(temporary.path())?;
            Backup::new(&from, &mut destination)?.run_to_completion(
                64,
                Duration::from_millis(10),
                None,
            )?;
            destination.pragma_update(None, "journal_mode", "DELETE")?;
            super::deletion::record_origin(&destination, temporary.path(), owner)?;
        }
        temporary
            .persist_noclobber(output)
            .map_err(|error| io(error.error))?;
        Ok(())
    }

    pub fn delete_project_file(&self) -> Result<()> {
        self.snapshot()?;
        let db = self.connect(false)?;
        db.pragma_update(None, "journal_mode", "DELETE")?;
        drop(db);
        self.wave_clear_cache()?;
        fs::remove_file(&self.0).map_err(io)
    }

    pub fn package_project(&self, output: &Path) -> Result<PathBuf> {
        fs::create_dir(output).map_err(io)?;
        let result = (|| {
            let source_folder = output.join("素材");
            fs::create_dir(&source_folder).map_err(io)?;
            let target = output
                .join(self.0.file_stem().unwrap_or_default())
                .with_extension("podedit");
            self.save_project_as(&target)?;
            let packaged = Self::open(&target)?;
            let mut paths = Vec::new();
            for asset in packaged.snapshot()?.assets {
                let base = asset.path.file_name().unwrap_or_default();
                let mut copy = source_folder.join(base);
                if copy.exists() {
                    copy = source_folder.join(format!("{}-{}", asset.id, base.to_string_lossy()));
                }
                fs::copy(&asset.path, &copy).map_err(io)?;
                paths.push((asset.id, copy.canonicalize().map_err(io)?));
            }
            packaged.write(|state| {
                for (id, path) in paths {
                    if let Some(asset) =
                        state.current.assets.iter_mut().find(|asset| asset.id == id)
                    {
                        asset.path = path;
                    }
                }
                if !state.current.assets.is_empty() {
                    state.current.audio_revision = Some(state.current.audio_revision() + 1);
                }
                Ok(!state.current.assets.is_empty())
            })?;
            Ok(target)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(output);
        }
        result
    }

    pub fn ingest_media(&self, items: Vec<ImportMedia>, append: bool) -> Result<()> {
        let snapshot = self.snapshot()?;
        if snapshot.assets.is_empty() && snapshot.draft.main_sequence.is_none() {
            self.timeline_compose(snapshot.revision, vec![])?;
        }
        for item in items {
            let asset = self.add_asset(&item.input, None)?;
            let stream = item.stream.unwrap_or(asset.media.primary_stream_index);
            asset.track(stream)?;
            if let Some(subtitle) = item.subtitle {
                if subtitle
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
                {
                    let text = fs::read_to_string(subtitle).map_err(io)?;
                    self.write_transaction(|_, tx| {
                        tx.execute_batch("CREATE TABLE IF NOT EXISTS reference_transcripts (asset TEXT, stream INTEGER, text TEXT NOT NULL, PRIMARY KEY(asset,stream));")?;
                        tx.execute("INSERT INTO reference_transcripts VALUES (?1,?2,?3) ON CONFLICT(asset,stream) DO UPDATE SET text=excluded.text",
                            params![asset.id, stream as i64, text])?;
                        Ok(true)
                    })?;
                } else {
                    self.import_track_srt(&asset.id, stream, &subtitle)?;
                }
            }
            self.speech_enqueue(&asset.id, stream)?;
            if append {
                let snapshot = self.snapshot()?;
                let sequence = snapshot.draft.project_sequence(&snapshot.assets)?;
                if !sequence.clips.iter().any(|clip| clip.source_id == asset.id) {
                    let end = sequence
                        .clips
                        .iter()
                        .map(|clip| clip.source_end_frame - clip.source_start_frame)
                        .sum();
                    self.timeline_edit(
                        snapshot.revision,
                        EditCommand::InsertAsset {
                            asset_id: asset.id,
                            at_frame: end,
                            stream: None,
                        },
                    )?;
                }
            }
        }
        Ok(())
    }

    pub fn relink_project_media(&self, folder: &Path) -> Result<usize> {
        let mut replacements = Vec::new();
        for asset in self.snapshot()?.assets {
            if asset.path.is_file() {
                continue;
            }
            let Some(name) = asset.path.file_name() else {
                continue;
            };
            let candidate = folder.join(name);
            if !candidate.is_file() {
                continue;
            }
            let probe = media::probe(&candidate)?;
            if probe.duration_us != asset.media.duration_us
                || probe.start_us != asset.media.start_us
                || probe
                    .tracks
                    .iter()
                    .map(|track| (track.stream_index, track.start_us, track.duration_us))
                    .ne(asset
                        .media
                        .tracks
                        .iter()
                        .map(|track| (track.stream_index, track.start_us, track.duration_us)))
            {
                continue;
            }
            replacements.push((asset.id, asset.path, candidate.canonicalize().map_err(io)?));
        }
        let mut count = 0;
        self.write(|state| {
            for (id, old, new) in replacements {
                if let Some(asset) = state
                    .current
                    .assets
                    .iter_mut()
                    .find(|asset| asset.id == id && asset.path == old)
                {
                    asset.path = new;
                    count += 1;
                }
            }
            if count > 0 {
                state.current.audio_revision = Some(state.current.audio_revision() + 1);
            }
            Ok(count > 0)
        })?;
        Ok(count)
    }
}

#[cfg(test)]
mod new_project_tests {
    use super::*;

    #[test]
    fn failed_ingest_does_not_leave_a_project_folder() {
        let parent = tempfile::tempdir().unwrap();
        let items = vec![ImportMedia {
            input: parent.path().join("missing.wav"),
            subtitle: None,
            stream: None,
        }];
        assert!(Store::create_project_in(parent.path(), "失败的项目", items, true).is_err());
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }

    #[test]
    fn adding_more_media_keeps_already_committed_items_when_a_later_input_fails() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["original.wav", "first-item.wav"].map(|name| temp.path().join(name));
        for path in &paths {
            let outcome = std::process::Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=sample_rate=48000:duration=0.25",
                ])
                .arg(path)
                .output()
                .unwrap();
            assert!(outcome.status.success(), "{outcome:?}");
        }
        let db = temp.path().join("example.podedit");
        let store = Store::create_empty(&db).unwrap();
        let item = |input| ImportMedia {
            input,
            subtitle: None,
            stream: None,
        };
        store
            .ingest_media(vec![item(paths[0].clone())], true)
            .unwrap();
        let before = store.timeline_document().unwrap();
        let failure = store
            .ingest_media(
                vec![
                    item(paths[1].clone()),
                    item(temp.path().join("missing.wav")),
                ],
                true,
            )
            .unwrap_err();
        assert_eq!(failure.code, "MEDIA_NOT_FOUND");
        let reopened = Store::open(&db).unwrap();
        assert_eq!(reopened.snapshot().unwrap().assets.len(), 2);
        let after = reopened.timeline_document().unwrap();
        assert!(after["revision"].as_u64().unwrap() > before["revision"].as_u64().unwrap());
        assert_eq!(
            after["timeline"]["clips"][0],
            before["timeline"]["clips"][0]
        );
        assert_eq!(after["timeline"]["clips"][1]["sourceId"], "asset-2");
    }

    #[test]
    fn archives_generated_files_but_keeps_the_original_media_link() {
        let originals = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let recording = originals.path().join("original.wav");
        let raw = vec![0u8; 32000];
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36u32 + raw.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&32000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        wav.extend_from_slice(&raw);
        fs::write(&recording, &wav).unwrap();
        let title = "第 01 期：访谈";
        let path = Store::create_project_in(
            parent.path(),
            title,
            vec![ImportMedia {
                input: recording.clone(),
                subtitle: None,
                stream: None,
            }],
            true,
        )
        .unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.project_files().unwrap().title.as_deref(), Some(title));
        assert_eq!(
            store.project_files().unwrap().cache_path.parent(),
            path.parent()
        );
        assert_eq!(
            store.snapshot().unwrap().assets[0].path,
            recording.canonicalize().unwrap()
        );
        assert_eq!(fs::read(recording).unwrap(), wav);
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 1);
    }
}
