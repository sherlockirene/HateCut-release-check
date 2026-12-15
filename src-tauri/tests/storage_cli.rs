#![cfg(target_os = "macos")]
use serde_json::Value;
use std::{fs, path::Path, process::Command};
fn run(home: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .env("HOME", home)
        .args(args)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}
const DATA: &str = "Library/Application Support/com.podcasteditor.desktop";
#[test]
fn preview_clear_reset_and_preserve_originals() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let data = home.join(DATA);
    for name in [
        "components/model.part",
        "speech/legacy.onnx",
        "sources/source-a/project.sqlite",
    ] {
        let path = data.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"demo").unwrap();
    }
    let original = home.join("source.wav");
    fs::write(&original, b"source").unwrap();
    std::os::unix::fs::symlink(&original, data.join("components/link")).unwrap();
    let preview = run(home, &["storage", "models"]);
    assert_eq!(preview["result"]["bytes"], 8, "{preview}");
    assert!(data.join("components/model.part").exists());
    assert_eq!(
        run(home, &["storage", "uninstall", "--apply"])["error"]["code"],
        "STORAGE_BUNDLE"
    );
    assert!(data.join("speech/legacy.onnx").exists());
    assert_eq!(run(home, &["storage", "models", "--apply"])["ok"], true);
    assert!(!data.join("components").exists() && !data.join("speech").exists());
    assert!(data.join("sources/source-a/project.sqlite").exists());
    for _ in 0..2 {
        let response = run(home, &["storage", "reset", "--apply"]);
        assert_eq!(response["ok"], true, "{response}");
    }
    assert!(!data.exists());
    assert_eq!(fs::read(original).unwrap(), b"source");
}
#[test]
fn redirected_parent_is_not_traversed() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let file = target
        .path()
        .join("Application Support/com.podcasteditor.desktop/components/demo");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"test").unwrap();
    std::os::unix::fs::symlink(target.path(), tmp.path().join("Library")).unwrap();
    assert_eq!(
        run(tmp.path(), &["storage", "reset", "--apply"])["error"]["code"],
        "STORAGE_PATH"
    );
    assert!(file.exists());
}
#[test]
fn active_download_blocks_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(DATA).join("components");
    fs::create_dir_all(&dir).unwrap();
    let lock = fs::File::create(dir.join("lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!(
        run(tmp.path(), &["storage", "models", "--apply"])["error"]["code"],
        "STORAGE_BUSY"
    );
    assert!(dir.exists());
}

#[test]
fn running_cli_blocks_reset() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp
        .path()
        .join(".local/share/podcast-desktop/agent/activity/demo");
    fs::create_dir_all(&dir).unwrap();
    let lock = fs::File::create(dir.join("call-demo.lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!(
        run(tmp.path(), &["storage", "reset", "--apply"])["error"]["code"],
        "STORAGE_BUSY"
    );
    assert!(dir.exists());
}

#[test]
fn preview_counts_hard_links_once_and_reset_excludes_integrations() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let agent = home.join(".local/share/podcast-desktop/agent");
    let cache = home.join("Library/Caches/podcast-desktop/WebKit/NetworkCache");
    fs::create_dir_all(&agent).unwrap();
    fs::create_dir_all(&cache).unwrap();
    fs::write(agent.join("sentinel"), b"keep").unwrap();
    fs::write(cache.join("record"), b"body").unwrap();
    fs::hard_link(cache.join("record"), cache.join("blob")).unwrap();
    let record = run(home, &["storage", "reset"]);
    assert_eq!(record["result"]["bytes"], 4, "{record}");
    assert!(!record["result"]["items"].to_string().contains("agent"));
    assert_eq!(run(home, &["storage", "inspect"])["result"]["bytes"], 8);
}

#[test]
fn download_cleanup_does_not_touch_models_or_unknown_files() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(DATA).join("components");
    fs::create_dir_all(&dir).unwrap();
    let part = dir.join(format!("align-{}.part", "a".repeat(64)));
    fs::write(&part, b"demo").unwrap();
    for name in [
        "unknown.part",
        "runtime.active",
        "speech.progress",
        "align.pause",
    ] {
        fs::write(dir.join(name), b"keep").unwrap();
    }
    assert_eq!(run(home, &["storage", "downloads"])["result"]["bytes"], 4);
    assert!(part.exists());
    let lock = fs::File::create(dir.join("lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!(
        run(home, &["storage", "downloads", "--apply"])["error"]["code"],
        "STORAGE_BUSY"
    );
    drop(lock);
    assert_eq!(run(home, &["storage", "downloads", "--apply"])["ok"], true);
    assert!(!part.exists());
    for name in [
        "unknown.part",
        "runtime.active",
        "speech.progress",
        "align.pause",
    ] {
        assert_eq!(fs::read(dir.join(name)).unwrap(), b"keep");
    }
}

#[test]
fn registered_skill_integration_and_external_data_are_never_cleanup_targets() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir().unwrap();
    // Match the CLI's canonical HOME even under macOS /var and /tmp aliases.
    let home = &tmp.path().canonicalize().unwrap();
    let agent = home.join(".local/share/podcast-desktop/agent");
    let skill_dir = home.join(".agents/skills/podcast-edit");
    let sibling = home.join(DATA).join("sources/source-fake/project.sqlite");
    let skill = skill_dir.join("SKILL.md");
    for dir in [&agent, &skill_dir, sibling.parent().unwrap()] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(&skill, b"fixture skill").unwrap();
    fs::write(agent.join("podcastctl"), b"fixture integration").unwrap();
    fs::write(
        agent.join("installation.json"),
        json!({
            "cli":vec![0u8;32],"skill":{"SKILL.md":Sha256::digest(b"fixture skill").to_vec()}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(&sibling, b"internal").unwrap();
    let inventory = run(home, &["storage", "inspect"]);
    assert!(
        inventory["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "Codex 技能")
    );
    for op in ["models", "reset"] {
        let plan = run(home, &["storage", op]);
        assert_eq!(plan["ok"], true, "{plan}");
        let rows = plan["result"]["items"].as_array().unwrap();
        for row in rows {
            let root = Path::new(row["path"].as_str().unwrap());
            assert!(!skill.starts_with(root) && !agent.starts_with(root));
            assert!(!row["name"].as_str().unwrap().contains("Codex"));
        }
        if op == "reset" {
            assert!(
                rows.iter()
                    .any(|row| sibling.starts_with(row["path"].as_str().unwrap()))
            );
        }
    }
    assert_eq!(fs::read(skill).unwrap(), b"fixture skill");
    assert_eq!(
        fs::read(agent.join("podcastctl")).unwrap(),
        b"fixture integration"
    );
}

#[test]
fn partial_download_aliases_do_not_follow_or_remove_user_files() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join(DATA).join("components");
    fs::create_dir_all(&dir).unwrap();
    let original = home.join("recording");
    fs::write(&original, b"source").unwrap();
    let symbolic = dir.join(format!("vad-{}.part", "a".repeat(64)));
    let linked = dir.join(format!("vad-{}.part", "b".repeat(64)));
    std::os::unix::fs::symlink(&original, &symbolic).unwrap();
    fs::hard_link(&original, &linked).unwrap();
    assert_eq!(
        run(home, &["storage", "downloads", "--apply"])["result"]["bytes"],
        0
    );
    assert!(symbolic.is_symlink() && linked.is_file());
    assert_eq!(fs::read(&original).unwrap(), b"source");
}

#[test]
fn speech_environment_is_described_by_backend_not_age() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(DATA).join("speech");
    fs::create_dir_all(&path).unwrap();
    let report = run(home.path(), &["storage", "inspect"]);
    assert!(
        report["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "Python 语音环境"),
        "{report}"
    );
    assert!(path.exists());
}
