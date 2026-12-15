use super::*;
use std::os::unix::fs::symlink;

fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let components = home
        .join("Library/Application Support")
        .join(ID)
        .join("components");
    fs::create_dir_all(&components).unwrap();
    let part = components.join(format!("vad-{}.part", "c".repeat(64)));
    fs::write(&part, b"fixture").unwrap();
    (tmp, home, part)
}

fn preview(home: &Path) -> (String, Permit) {
    let mut pending = None;
    let (plan, disk) = select(
        home,
        None,
        "main".into(),
        "clean",
        false,
        vec![],
        vec!["downloads".into()],
        None,
        None,
        &mut pending,
    )
    .unwrap();
    assert!(!disk);
    assert_eq!(plan["items"].as_array().unwrap().len(), 1);
    (plan["token"].as_str().unwrap().into(), pending.unwrap())
}

fn apply(home: &Path, token: String, permit: Permit) -> Result<Value> {
    select(
        home,
        None,
        "main".into(),
        "clean",
        true,
        vec![],
        vec!["downloads".into()],
        Some(token),
        Some(permit),
        &mut None,
    )
    .map(|v| v.0)
}

#[test]
fn selection_rejects_empty_unknown_readonly_expired_and_mismatched_requests() {
    let (_tmp, home, file) = fixture();
    let (rows, _, _) = inventory(&home, None, &[]).unwrap();
    for selected in [
        vec![],
        vec!["app".into()],
        vec![file.to_string_lossy().into_owned()],
        vec!["downloads".into(), "downloads".into()],
    ] {
        assert!(chosen(rows.clone(), &selected).is_err());
    }
    let (_, p) = preview(&home);
    assert!(apply(&home, "other".into(), p).is_err());
    let (token, mut p) = preview(&home);
    p.until = Instant::now();
    assert!(apply(&home, token, p).is_err());
    assert!(file.exists());
}

#[test]
fn preview_identity_lease_and_selected_only_apply() {
    let (_tmp, home, file) = fixture();
    let dir = file.parent().unwrap();
    let unrelated = dir.join("other.part");
    fs::write(&unrelated, b"unknown").unwrap();
    let (token, p) = preview(&home);
    fs::rename(&file, dir.join("original")).unwrap();
    fs::write(&file, b"fixture").unwrap();
    assert!(apply(&home, token, p).is_err());
    let (token, p) = preview(&home);
    let _guard = optional::installer_guard(dir).unwrap();
    assert!(apply(&home, token, p).is_err());
    drop(_guard);
    assert!(file.exists());
    let (token, p) = preview(&home);
    let result = apply(&home, token, p).unwrap();
    assert_eq!(result["results"][0]["success"], true, "{result}");
    assert!(!file.exists() && unrelated.exists() && dir.join("original").exists());
}

#[test]
fn optional_shared_runtime_and_unknown_files_never_become_selection() {
    let (_tmp, home, file) = fixture();
    let dir = file.parent().unwrap();
    for (id, names) in [
        ("runtime", crate::components::names("runtime").unwrap()),
        ("vad", &["vad.onnx"][..]),
    ] {
        let leaf = format!("{id}-fixture");
        fs::write(dir.join(format!("{id}.active")), &leaf).unwrap();
        let path = dir.join(&leaf);
        fs::create_dir(&path).unwrap();
        for name in names
            .iter()
            .copied()
            .chain(["public.pem", "manifest.json", "signature"])
        {
            fs::write(path.join(name), b"not-signed").unwrap();
        }
    }
    let (rows, _, _) = inventory(&home, None, &[]).unwrap();
    assert!(chosen(rows, &["runtime".into()]).is_err());
    let usage = File::open(dir).unwrap();
    usage.lock_shared().unwrap();
    assert!(optional::exclusive_use(dir).is_err());
    drop(usage);
    assert!(optional::exclusive_use(dir).is_ok());
    let result = select(
        &home,
        None,
        "main".into(),
        "clean",
        false,
        vec![],
        vec!["vad".into()],
        None,
        None,
        &mut None,
    );
    assert!(result.is_err(), "unverified component");
    fs::write(dir.join("vad-fixture/custom"), b"unknown").unwrap();
    let (rows, _, _) = inventory(&home, None, &[]).unwrap();
    assert!(chosen(rows, &["vad".into()]).is_err());
    assert!(file.exists() && dir.join("vad.active").exists());
}

#[test]
fn only_matched_disk_cache_is_offered_never_removed_by_path() {
    let (_tmp, home, _) = fixture();
    for scope in [ID, "podcast-desktop"] {
        let dir = home
            .join("Library/Caches")
            .join(scope)
            .join("WebKit/NetworkCache");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("body"), b"demo").unwrap();
    }
    let (rows, _, _) = inventory(&home, Some(ID), &[]).unwrap();
    let current = format!("disk:{ID}");
    assert!(chosen(rows.clone(), &["disk:podcast-desktop".into()]).is_err());
    let selection = chosen(rows, &[current]).unwrap();
    assert!(execute(&selection, &home, None).is_err());
    assert!(execute(&selection, &home, Some(ID)).unwrap().0);
    assert!(selection[0].paths[0].join("body").is_file());
}

#[test]
fn result_keeps_each_item_status_after_file_or_webkit_failure() {
    let (_tmp, _home, file) = fixture();
    let row = |id: &str, target| Row::info(id, id, "", vec![], 1).offer(target);
    let rows = vec![
        row(
            "downloads",
            Target::Downloads(vec![Stamp::ordinary(&file).unwrap()]),
        ),
        row(
            "failed",
            Target::Downloads(vec![Stamp::ordinary(&file).unwrap()]),
        ),
        row(
            "disk:demo",
            Target::Disk("demo".into(), Stamp::new(file.parent().unwrap()).unwrap()),
        ),
    ];
    let mut result = json!({"results":outcomes(&rows,apply_row)});
    disk_error(&mut result, "system pending".into());
    let statuses = &result["results"];
    assert_eq!(statuses[0]["success"], true);
    assert_eq!(statuses[1]["success"], false);
    assert_eq!(statuses[2]["success"], false);
    assert_eq!(statuses[2]["message"], "system pending");
}

#[test]
fn redirected_parent_after_preview_does_not_follow_links() {
    let (tmp, home, file) = fixture();
    let (token, p) = preview(&home);
    let elsewhere = tmp.path().join("keeper");
    let dir = file.parent().unwrap();
    fs::rename(dir, &elsewhere).unwrap();
    symlink(&elsewhere, dir).unwrap();
    assert!(apply(&home, token, p).is_err());
    assert!(file.exists());
}

#[test]
fn known_project_rechecks_source_and_guard_before_cache_only_removal() {
    use crate::{live::Store, pcm_cache};
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let db = home.join("demo.podedit");
    let audio = home.join("fixture.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=f=440:r=48000:d=0.2"
            ])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    let store = Store::create_empty(&db).unwrap();
    store.add_asset(&audio, None).unwrap();
    let root = pcm_cache::directory(&db);
    fs::create_dir_all(&root).unwrap();
    let guard = File::create(root.join("guard")).unwrap();
    let cache = root.join(format!("{}.peaks", "a".repeat(64)));
    let user = root.join("decode-personal.wav");
    fs::write(&cache, b"generated").unwrap();
    fs::write(&user, b"keep").unwrap();
    let id = register_project(&db).unwrap();
    let query = || projects::rows(std::slice::from_ref(&id), &home).unwrap();
    let rows = query();
    assert_eq!(rows[0].group, "clear", "{rows:?}");
    guard.lock_shared().unwrap();
    assert!(execute(&rows, &home, None).is_err());
    drop(guard);
    let orphan = audio.with_extension("away");
    fs::rename(&audio, &orphan).unwrap();
    assert_eq!(query()[0].group, "locked");
    assert!(execute(&rows, &home, None).is_err());
    fs::rename(&orphan, &audio).unwrap();
    assert!(cache.exists());
    let rows = query();
    let (_, results) = execute(&rows, &home, None).unwrap();
    assert_eq!(results[0]["success"], true);
    assert!(!cache.exists() && audio.exists() && user.exists() && db.exists());
}

#[test]
fn python_environment_and_native_registry_are_separate_locked_rows() {
    let (_tmp, home, part) = fixture();
    let components = part.parent().unwrap();
    let python = components.parent().unwrap().join("speech");
    let registry = components.join("native-profiles/example");
    fs::create_dir_all(&python).unwrap();
    fs::create_dir_all(&registry).unwrap();
    fs::write(python.join("pyvenv.cfg"), "test").unwrap();
    fs::write(registry.join("manifest.json"), "{}").unwrap();
    let (rows, _, _) = inventory(&home, None, &[]).unwrap();
    for (name, bytes) in [("Python 语音环境", 4), ("独立原生语音方案", 2)] {
        let row = rows.iter().find(|r| r.name == name).unwrap();
        assert_eq!(row.group, "locked");
        assert!(matches!(row.target, Target::Locked));
        assert_eq!(row.bytes, bytes);
    }
    assert!(chosen(rows, &["native-profiles".into()]).is_err());
}
