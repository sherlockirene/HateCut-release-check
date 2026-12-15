use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn create(root: &Path, name: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .args(["project", "create", "--output"])
        .arg(root)
        .args(["--name", name])
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn new_project_is_saved_in_a_single_named_folder_without_overwriting() {
    let root = tempfile::tempdir().unwrap();
    let name = "第 1 期·访谈";
    let path = root.path().join(name).join(format!("{name}.podedit"));
    let receipt = create(root.path(), name);
    assert_eq!(
        receipt["result"]["path"],
        path.to_str().unwrap(),
        "{receipt}"
    );
    assert!(path.is_file());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);

    let sentinel = path.parent().unwrap().join("原文件.txt");
    fs::write(&sentinel, "保留").unwrap();
    assert_eq!(
        create(root.path(), name)["error"]["code"],
        "PROJECT_FOLDER_EXISTS"
    );
    assert_eq!(fs::read_to_string(sentinel).unwrap(), "保留");

    fs::write(root.path().join("同名文件"), "也要保留").unwrap();
    assert_eq!(
        create(root.path(), "同名文件")["error"]["code"],
        "PROJECT_FOLDER_EXISTS"
    );
    assert_eq!(
        fs::read_to_string(root.path().join("同名文件")).unwrap(),
        "也要保留"
    );
}

#[test]
fn project_title_cannot_escape_the_selected_parent() {
    let root = tempfile::tempdir().unwrap();
    let selected = root.path().join("保存目录");
    fs::create_dir(&selected).unwrap();
    assert_eq!(
        create(&selected, "..")["error"]["code"],
        "INVALID_PROJECT_NAME"
    );
    let receipt = create(&selected, "../第 2 期:续集");
    assert_eq!(
        receipt["result"]["path"],
        selected
            .join("..-第 2 期-续集")
            .join("..-第 2 期-续集.podedit")
            .to_str()
            .unwrap(),
        "{receipt}"
    );
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn delete_previews_scope_and_requires_the_same_confirmed_target() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().canonicalize().unwrap();
    let name = "合成项目";
    let created = create(&home, name);
    let project = Path::new(created["result"]["path"].as_str().unwrap());
    let run = |options: &[&str]| -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env("HOME", &home)
            .arg("--project")
            .arg(project)
            .args(["project", "delete"])
            .args(options)
            .output()
            .unwrap();
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let preview = run(&[]);
    assert_eq!(preview["result"]["directory"], true, "{preview}");
    assert_eq!(
        preview["result"]["target"],
        home.join(name).to_str().unwrap()
    );
    let token = preview["result"]["token"].as_str().unwrap();
    assert_eq!(run(&["--apply"])["error"]["code"], "CONFIRM_REQUIRED");
    let second = home.join(name).join("另一个.podedit");
    fs::write(&second, b"neighbor").unwrap();
    assert_eq!(
        run(&["--apply", "--id", token])["error"]["code"],
        "PROJECT_CHANGED"
    );
    assert_eq!(run(&[])["result"]["directory"], false);
    assert!(project.is_file() && second.is_file());
}
