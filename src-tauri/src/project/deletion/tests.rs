use super::*;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;

// Only a test-directory rename: these tests never call Finder or the system Trash.
fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let db = Store::create_project_in(&root, "访谈", vec![], false).unwrap();
    (tmp, db, root.join("mock-trash"))
}
fn remove(db: &Path, token: &str, bin: &Path) -> Result<()> {
    apply(db, token, |p| fs::rename(&p.path, bin).map_err(io))
}
fn plan(db: &Path) -> DeletePreview {
    Store::preview_delete(db).unwrap()
}

#[test]
fn whole_folder_is_recovered_together_and_external_links_are_not_followed() {
    let (_tmp, db, bin) = fixture();
    let folder = db.parent().unwrap();
    let original = folder.parent().unwrap().join("原音.wav");
    fs::write(&original, b"external").unwrap();
    #[cfg(unix)]
    symlink(&original, folder.join("链接")).unwrap();
    fs::write(folder.join("导出.wav"), b"inside").unwrap();
    fs::create_dir(folder.join("素材")).unwrap();
    fs::write(folder.join("素材/录音.wav"), b"inside").unwrap();
    Store::open(&db)
        .unwrap()
        .rename_project("改过显示名")
        .unwrap();
    let preview = plan(&db);
    assert!(preview.directory);
    assert_eq!(preview.target, folder);
    remove(&db, &preview.token, &bin).unwrap();
    assert!(!folder.exists());
    assert!(bin.join("访谈.podedit").is_file());
    assert!(bin.join("导出.wav").is_file() && bin.join("素材/录音.wav").is_file());
    assert_eq!(fs::read(original).unwrap(), b"external");
}

#[test]
fn old_folder_requires_only_known_generated_entries() {
    let (_tmp, db, bin) = fixture();
    Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TABLE project_folder_origin")
        .unwrap();
    let root = db.parent().unwrap();
    fs::write(root.join(".DS_Store"), b"").unwrap();
    fs::write(db.with_extension("speech.lock"), b"").unwrap();
    let cache = pcm_cache::directory(&db);
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("guard"), b"").unwrap();
    fs::write(
        cache.join(format!("{}.peaks", "a".repeat(64))),
        b"generated",
    )
    .unwrap();
    assert!(plan(&db).directory);
    fs::write(root.join("旧的导出.wav"), b"keep").unwrap();
    let preview = plan(&db);
    assert!(!preview.directory);
    remove(&db, &preview.token, &bin).unwrap();
    assert!(bin.is_file() && root.is_dir());
    assert_eq!(fs::read(root.join("旧的导出.wav")).unwrap(), b"keep");
    assert!(!cache.join(format!("{}.peaks", "a".repeat(64))).exists());
}

#[test]
fn same_name_copy_or_nested_project_does_not_grant_directory_ownership() {
    let (_tmp, db, bin) = fixture();
    let root = db.parent().unwrap();
    let new = root.parent().unwrap().join("同名");
    fs::create_dir(&new).unwrap();
    let copy = new.join("同名.podedit");
    Store::open(&db).unwrap().save_project_as(&copy).unwrap();
    assert!(!plan(&copy).directory);
    let nested = Store::create_project_in(root, "另一期", vec![], false).unwrap();
    let preview = plan(&db);
    assert!(!preview.directory);
    remove(&db, &preview.token, &bin).unwrap();
    assert!(nested.is_file() && copy.is_file() && bin.is_file());
}

#[test]
fn fresh_identity_required_and_trash_failure_never_falls_back_to_unlink() {
    let (_tmp, db, bin) = fixture();
    let preview = plan(&db);
    let dir = db.parent().unwrap();
    fs::write(dir.join("刚加入.txt"), b"new").unwrap();
    assert_eq!(
        remove(&db, &preview.token, &bin).unwrap_err().code,
        "PROJECT_CHANGED"
    );
    let token = plan(&db).token;
    assert!(apply(&db, &token, |_| Err(Error::new("FAIL", "模拟拒绝"))).is_err());
    assert!(db.exists() && !bin.exists());
    fs::rename(dir, dir.with_extension("old")).unwrap();
    Store::create_project_in(dir.parent().unwrap(), "访谈", vec![], false).unwrap();
    assert_eq!(
        remove(&db, &token, &bin).unwrap_err().code,
        "PROJECT_CHANGED"
    );
    assert!(db.is_file() && !bin.exists());
}

#[test]
fn busy_audio_speech_and_database_stop_removal() {
    let (_tmp, db, bin) = fixture();
    let cache = pcm_cache::directory(&db);
    fs::create_dir(&cache).unwrap();
    for file in [cache.join("guard"), db.with_extension("speech.lock")] {
        let lock = fs::File::create(file).unwrap();
        let preview = plan(&db);
        lock.lock_shared().unwrap();
        assert_eq!(
            remove(&db, &preview.token, &bin).unwrap_err().code,
            "PROJECT_BUSY"
        );
    }
    let token = plan(&db).token;
    let active = Connection::open(&db).unwrap();
    active.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(remove(&db, &token, &bin).unwrap_err().code, "PROJECT_BUSY");
    assert!(db.exists() && !bin.exists());
}

#[cfg(unix)]
#[test]
fn reject_redirected_parent_database_or_cache() {
    let (_tmp, db, bin) = fixture();
    let folder = db.parent().unwrap();
    let alias = folder.parent().unwrap().join("alias");
    symlink(folder, &alias).unwrap();
    assert!(Store::preview_delete(&alias.join("访谈.podedit")).is_err());
    symlink(&db, &bin).unwrap();
    assert!(Store::preview_delete(&bin).is_err());
    let preview = plan(&db);
    symlink(folder.parent().unwrap(), pcm_cache::directory(&db)).unwrap();
    assert!(remove(&db, &preview.token, &bin).is_err());
    assert!(db.exists() && folder.is_dir());
}

#[test]
fn ambiguous_legacy_cache_and_neighbor_files_remain_untouched() {
    let (_tmp, db, bin) = fixture();
    Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TABLE project_folder_origin")
        .unwrap();
    let cache = pcm_cache::directory(&db);
    fs::create_dir(&cache).unwrap();
    let unrelated = cache.join("decode-personal-recording.wav");
    fs::write(&unrelated, b"keep").unwrap();
    let preview = plan(&db);
    assert!(!preview.directory);
    remove(&db, &preview.token, &bin).unwrap();
    assert!(db.parent().unwrap().exists() && bin.is_file());
    assert_eq!(fs::read(unrelated).unwrap(), b"keep");
}

#[test]
fn replacing_an_entry_after_the_final_inventory_never_redirects_the_mover() {
    let (_tmp, db, bin) = fixture();
    let token = plan(&db).token;
    let moved = apply(&db, &token, |stamp| {
        fs::rename(&stamp.path, stamp.path.with_extension("old")).unwrap();
        fs::create_dir(&stamp.path).unwrap();
        stamp.verify()?;
        fs::rename(&stamp.path, &bin).map_err(io)
    });
    assert!(moved.is_err() && !bin.exists() && db.parent().unwrap().is_dir());
}

fn generated_fixture(db: &Path) -> (PathBuf, PathBuf) {
    let cache = pcm_cache::directory(db);
    fs::create_dir_all(&cache).unwrap();
    let guard = cache.join("guard");
    fs::write(&guard, b"").unwrap();
    let peaks = cache.join(format!("{}.peaks", "a".repeat(64)));
    fs::write(&peaks, b"1234").unwrap();
    (guard, peaks)
}

#[test]
fn home_audio_generation_is_owner_bound_and_cancel_is_side_effect_free() {
    let (_tmp, db, _bin) = fixture();
    let owner = "cancel";
    let serial = background::open(&db, owner).unwrap();
    assert!(!background::busy_now(&db, owner, serial).unwrap());
    let task = background::acquire(&db, owner, serial).unwrap();
    let wave = background::Wave::new(task.clone());
    assert!(background::busy_now(&db, owner, serial).unwrap());
    assert!(background::leave(&db, "other", serial, true).is_err());
    assert!(Store::home_clear(&db, owner).is_err());
    assert!(!task.stopped() && !task.detached());
    background::leave(&db, owner, serial, false).unwrap();
    assert!(task.detached() && !task.stopped());
    assert!(Store::home_clear(&db, "other").is_err());
    assert!(background::acquire(&db, owner, serial).is_err());
    let second = background::open(&db, owner).unwrap();
    assert!(background::leave(&db, owner, serial, true).is_err());
    assert!(!task.stopped() && !task.detached());
    drop(wave);
    assert!(!background::busy_now(&db, owner, second).unwrap());
    background::leave(&db, owner, second, true).unwrap();
    assert!(task.stopped());
    let maintenance = Maintenance::lock(&db, owner).unwrap();
    assert_eq!(
        maintenance
            .stop(std::time::Instant::now())
            .unwrap_err()
            .code,
        "AUDIO_DRAIN_TIMEOUT"
    );
    assert!(background::open(&db, owner).is_err());
    drop(task);
    maintenance.stop(std::time::Instant::now()).unwrap();
}

#[test]
fn home_audio_single_delete_confirmation_allows_only_owned_writes() {
    let (_tmp, db, bin) = fixture();
    let (guard, peaks) = generated_fixture(&db);
    let owner = "delete";
    let serial = background::open(&db, owner).unwrap();
    let task = background::acquire(&db, owner, serial).unwrap();
    let pcm = File::open(guard).unwrap();
    pcm.lock_shared().unwrap();
    let speech = File::create(db.with_extension("speech.lock")).unwrap();
    speech.lock().unwrap();
    background::leave(&db, owner, serial, false).unwrap();
    let preview = Store::home_preview(&db, owner).unwrap();
    assert!(preview.directory && preview.token.starts_with("audio:"));
    assert!(!task.stopped() && peaks.exists()); // Dismissing this preview is inert.
    let store = Store::open(&db).unwrap();
    let snapshot = store.write(|_| Ok(true)).unwrap();
    task.published(snapshot.change);
    fs::write(&peaks, b"changed during dialog").unwrap();
    let child = std::thread::spawn(move || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !task.stopped() {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop((pcm, speech, task));
    });
    confirmed(&db, owner, &preview.token, |p| {
        fs::rename(&p.path, &bin).map_err(io)
    })
    .unwrap();
    child.join().unwrap();
    assert!(!db.exists() && bin.join("访谈.podedit").is_file());
}

#[test]
fn home_audio_live_preview_rejects_unconfirmed_file_or_foreign_change_before_stopping() {
    for entry in [false, true] {
        let (_tmp, db, _bin) = fixture();
        let owner = "changed";
        let serial = background::open(&db, owner).unwrap();
        let task = background::acquire(&db, owner, serial).unwrap();
        background::leave(&db, owner, serial, false).unwrap();
        let preview = Store::home_preview(&db, owner).unwrap();
        if entry {
            fs::write(db.parent().unwrap().join("new.txt"), "keep").unwrap();
        } else {
            Store::open(&db).unwrap().write(|_| Ok(true)).unwrap();
        }
        assert_eq!(
            confirmed(&db, owner, &preview.token, |_| panic!("must not move"))
                .unwrap_err()
                .code,
            "PROJECT_CHANGED"
        );
        assert!(!task.stopped() && db.exists());
    }
}

#[test]
fn home_audio_clear_after_drain_keeps_unknown_files_and_respects_external_locks() {
    let (_tmp, db, _bin) = fixture();
    let (guard, peaks) = generated_fixture(&db);
    let owner = "clear";
    let unrelated = guard.with_file_name("decode-personal.wav");
    fs::write(&unrelated, "keep").unwrap();
    let serial = background::open(&db, owner).unwrap();
    let task = background::acquire(&db, owner, serial).unwrap();
    let pcm = File::open(&guard).unwrap();
    pcm.lock_shared().unwrap();
    background::leave(&db, owner, serial, false).unwrap();
    drop(task);
    assert_eq!(
        Store::home_clear(&db, owner).unwrap_err().code,
        "AUDIO_DRAIN_TIMEOUT"
    );
    assert!(peaks.exists());
    drop(pcm);
    let other = File::create(db.with_extension("speech.lock")).unwrap();
    other.lock().unwrap();
    assert_eq!(
        Store::home_clear(&db, owner).unwrap_err().code,
        "AUDIO_DRAIN_TIMEOUT"
    );
    assert!(peaks.exists());
    drop(other);
    assert_eq!(Store::home_clear(&db, owner).unwrap(), 4);
    assert!(unrelated.exists() && db.exists() && !peaks.exists());
    assert!(background::acquire(&db, owner, serial).is_err());
}

#[cfg(unix)]
#[test]
fn home_audio_real_desktop_queue_and_wave_stop_before_clear_and_resume() {
    use crate::project::files::ImportMedia;
    use std::{
        env,
        process::Command,
        thread,
        time::{Duration, Instant},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    // A private worker fixture; neither the desktop's config nor any models
    // are touched. Real ingest, worker protocol, FFmpeg, pause and queue drain.
    if env::var_os("PODCAST_AUDIO_LEAVE_TEST").is_none() {
        let config = root.join("config.json");
        let worker = serde_json::json!({"program":"/bin/sh","model":"synthetic",
            "args":["-c",r#"while read -r line; do sleep 0.1; echo '{"items":[]}'; done"#]});
        fs::write(
            &config,
            serde_json::json!({"transcribe":worker,"align":worker}).to_string(),
        )
        .unwrap();
        let status=Command::new(env::current_exe().unwrap())
            .args(["--exact","project::deletion::tests::home_audio_real_desktop_queue_and_wave_stop_before_clear_and_resume","--nocapture"])
            .env("PODCAST_SPEECH_CONFIG",config)
            .env("PODCAST_AUDIO_LEAVE_TEST",root.join("ok"))
            .status().unwrap();
        assert!(status.success() && root.join("ok").is_file());
        return;
    }
    let source = root.join("tone.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=r=48000:d=63"
            ])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    for mode in ["continue", "pause", "clear"] {
        let path = Store::create_project_in(
            &root,
            mode,
            vec![ImportMedia {
                input: source.clone(),
                stream: None,
                subtitle: None,
            }],
            true,
        )
        .unwrap();
        let store = Store::open(&path).unwrap();
        store.speech_prepare().unwrap();
        let serial = background::open(&path, mode).unwrap();
        let worker = background::acquire(&path, mode, serial).unwrap();
        let reader = worker.clone();
        let asset = store.snapshot().unwrap().assets.remove(0);
        let id = asset.id.clone();
        let runner = Store::open(&path).unwrap();
        let handle = thread::spawn(move || runner.speech_run_with_events(&reader, |_| {}));
        let until = Instant::now() + Duration::from_secs(8);
        while !worker.speech.load(std::sync::atomic::Ordering::Acquire) {
            assert!(
                Instant::now() < until && !handle.is_finished(),
                "worker admission"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(background::busy_now(&path, mode, serial).unwrap());
        let cache = pcm_cache::directory(&path);
        let wave = (mode == "clear").then(|| {
            let scan = background::Wave::new(worker.clone());
            let cache = cache.clone();
            thread::spawn(move || {
                let mut count = 0;
                let checks = std::cell::Cell::new(0);
                let result = pcm_cache::waveform_until(&cache, &asset, 0, &|| {
                    checks.set(checks.get() + 1);
                    if checks.get() > 4 {
                        while !scan.0.stopped() {
                            assert!(Instant::now() < until);
                            thread::sleep(Duration::from_millis(5));
                        }
                        return Err(Error::new("AUDIO_CLOSED", "cancelled"));
                    }
                    Ok(())
                });
                if result.is_err() {
                    count += 1;
                }
                (checks.get(), count)
            })
        });
        if wave.is_some() {
            while !cache.join("background-waveform.lock").exists() {
                assert!(Instant::now() < until);
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(pcm_cache::clear(&cache).unwrap_err().code, "PCM_CACHE_BUSY");
        }
        background::leave(&path, mode, serial, mode == "pause").unwrap();
        assert!(worker.detached());
        drop(worker);
        if let Some(wave) = wave {
            Store::home_clear(&path, mode).unwrap();
            let (checks, errors) = wave.join().unwrap();
            assert!(checks > 4 && errors == 1);
            assert_eq!(pcm_cache::size(&cache).unwrap(), 0);
        }
        handle.join().unwrap().unwrap();
        let status = serde_json::to_value(store.speech_status().unwrap()).unwrap();
        assert_eq!(status[0]["running"], 0);
        if mode != "continue" {
            assert_eq!(status[0]["paused"], true, "{status}");
            assert!(status[0]["queued"].as_u64().unwrap() > 0);
            assert!(!store.speech_pending().unwrap());
            if mode == "clear" {
                assert_eq!(pcm_cache::size(&cache).unwrap(), 0);
            }
            store.speech_prepare().unwrap();
            assert!(!store.speech_pending().unwrap());
            store.speech_resume(&id, 0).unwrap();
            assert!(store.speech_pending().unwrap());
            store.speech_run().unwrap();
        }
        let complete = serde_json::to_value(store.speech_status().unwrap()).unwrap();
        assert_eq!(complete[0]["queued"], 0, "{complete}");
        assert_eq!(complete[0]["failed"], 0);
        assert!(complete[0]["done"].as_u64().unwrap() >= 2);
        assert!(source.is_file());
    }
    fs::write(env::var_os("PODCAST_AUDIO_LEAVE_TEST").unwrap(), "ok").unwrap();
}
