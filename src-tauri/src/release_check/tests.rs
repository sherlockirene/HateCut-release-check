use super::*;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

fn layout() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::Builder::new()
        .prefix("hatecut-release-check.")
        .tempdir_in(std::env::temp_dir().canonicalize().unwrap())
        .unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        root.path().join("request.json"),
        r#"{"mode":"update","from":"0.1.1701","to":"0.1.1702"}"#,
    )
    .unwrap();
    let exe = root
        .path()
        .join("HateCut Preview.app/Contents/MacOS/podcast-desktop");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, b"synthetic path").unwrap();
    (root, exe)
}

#[test]
fn only_accepts_exact_opt_in_in_a_private_preview_bundle() {
    let (root, exe) = layout();
    assert_eq!(
        Session::open(&exe, BUNDLE_ID, Some(ARG))
            .unwrap_or_else(|e| panic!("{}", e.code))
            .root,
        root.path()
    );
    assert!(Session::open(&exe, BUNDLE_ID, None).is_err());
    assert!(Session::open(&exe, "com.podcasteditor.desktop", Some(ARG)).is_err());
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Session::open(&exe, BUNDLE_ID, Some(ARG)).is_err());
}

#[test]
fn rejects_symlinks_and_non_increasing_release_pair() {
    let (root, exe) = layout();
    let file = root.path().join("request.json");
    let wrong_pair = r#"{"mode":"update","from":"0.1.1702","to":"0.1.1701"}"#;
    fs::write(&file, wrong_pair).unwrap();
    assert!(Session::open(&exe, BUNDLE_ID, Some(ARG)).is_err());
    fs::remove_file(&file).unwrap();
    let actual = root.path().join("external.json");
    fs::write(
        &actual,
        r#"{"mode":"discover","from":"0.1.1701","to":"0.1.1702"}"#,
    )
    .unwrap();
    symlink(actual, file).unwrap();
    assert!(Session::open(&exe, BUNDLE_ID, Some(ARG)).is_err());
}

#[test]
fn discovery_distinguishes_disabled_wrong_arch_and_wrong_version() {
    let (root, exe) = layout();
    let open = || Session::open(&exe, BUNDLE_ID, Some(ARG)).unwrap();
    let session = open();
    let mut reply = json!({
        "current": "0.1.1701", "version": "0.1.1702", "arch": "x64",
        "available": true, "automatic": true,
    });
    assert!(session.check_discovery(&reply, "x64").is_ok());
    assert!(session.check_discovery(&reply, "arm64").is_err());
    reply["version"] = json!("0.1.1703");
    assert!(session.check_discovery(&reply, "x64").is_err());

    fs::write(
        root.path().join("request.json"),
        r#"{"mode":"discover","from":"0.1.1701","to":"0.1.1702"}"#,
    )
    .unwrap();
    let session = open();
    let mut reply = json!({
        "current": "0.1.1701", "version": "0.1.1701", "arch": "arm64",
        "available": false, "automatic": false,
    });
    assert!(session.check_discovery(&reply, "arm64").is_ok());
    reply["channel"] = json!("disabled");
    assert!(session.check_discovery(&reply, "arm64").is_err());
}

#[test]
fn restart_never_recreates_missing_project_or_accepts_a_changed_snapshot() {
    let (root, exe) = layout();
    let session = Session::open(&exe, BUNDLE_ID, Some(ARG)).unwrap();
    assert!(session.verify_project("x64").is_err());
    session.remember_project("x64").unwrap();
    session.verify_project("x64").unwrap();
    assert!(session.verify_project("arm64").is_err());
    assert!(session.remember_project("x64").is_err());
    Store::open(&root.path().join(PROJECT))
        .unwrap()
        .snapshot_rename(1, "意外改动")
        .unwrap();
    assert!(session.verify_project("x64").is_err());
    fs::remove_file(root.path().join(PROJECT)).unwrap();
    assert!(session.verify_project("x64").is_err());
    assert!(!root.path().join(PROJECT).exists());
}
