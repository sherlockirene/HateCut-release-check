use serde_json::Value;
use std::process::Command;
#[test]
fn components_are_project_independent_and_reject_untrusted_packages() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env("HOME", home.path())
            .env_remove("PODCAST_SPEECH_CONFIG")
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let list = run(&["components", "list"]);
    assert_eq!(
        list["result"]["items"].as_array().map(Vec::len),
        Some(3),
        "{list}"
    );
    assert_eq!(
        run(&["components", "remove", "--id", "../bad"])["error"]["code"],
        "COMPONENT_ID"
    );
    assert_eq!(
        run(&[
            "components",
            "install",
            "--id",
            "speech",
            "--input",
            home.path().to_str().unwrap()
        ])["error"]["code"],
        if cfg!(target_os = "macos") {
            "COMPONENT_SOURCE"
        } else {
            "COMPONENT_PLATFORM"
        }
    );
    assert_eq!(
        run(&["components", "list"])["result"]["items"][0]["installed"],
        false
    );
}

#[cfg(target_os = "macos")]
#[test]
fn installed_component_dependencies_and_signature_are_checked() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env("HOME", home.path())
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let dir = home.path().to_str().unwrap();
    assert_eq!(
        run(&["components", "install", "--id", "punctuate", "--input", dir])["error"]["code"],
        "COMPONENT_DEPENDENCY"
    );
    std::fs::write(home.path().join("speech.json"), "{}").unwrap();
    std::fs::write(home.path().join("speech.json.sig"), "invalid").unwrap();
    assert_eq!(
        run(&["components", "inspect", "--id", "speech", "--input", dir])["error"]["code"],
        "COMPONENT_INVALID"
    );
}

#[test]
fn catalog_uses_only_an_explicit_component_source() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env("HOME", home.path())
            .env_remove("PODCAST_COMPONENT_SOURCE")
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let list = run(&["components", "list"]);
    let repo = env!("HATECUT_CLIENT_COMPONENTS");
    if repo.is_empty() {
        assert_eq!(list["result"]["source"], "");
        let local = run(&["components", "catalog"]);
        assert_eq!(local["result"]["models"], list["result"]["models"]);
        if cfg!(target_os = "macos") {
            for command in [
                &["components", "inspect", "--id", "runtime"][..],
                &["components", "setup"],
                &["components", "install", "--id", "speech"],
            ] {
                assert_eq!(
                    run(command)["error"]["code"],
                    "COMPONENT_UNCONFIGURED",
                    "{command:?}"
                );
            }
            let after = run(&["components", "list"]);
            assert_eq!(after["result"]["models"], local["result"]["models"]);
        }
    } else {
        let tag = if cfg!(target_arch = "aarch64") {
            "v0.1.8-beta.1"
        } else {
            "v0.1.9-beta.1"
        };
        assert_eq!(
            list["result"]["source"],
            format!("https://github.com/{repo}/releases/download/{tag}")
        );
    }
    let catalog = run(&[
        "components",
        "catalog",
        "--input",
        home.path().to_str().unwrap(),
    ]);
    let items = catalog["result"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert!(
        items
            .iter()
            .all(|i| i["error"]["code"] == "COMPONENT_SOURCE")
    );
}

#[test]
fn setup_reports_missing_source_and_skips_installed_speech() {
    let home = tempfile::tempdir().unwrap();
    let call = || {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env("HOME", home.path())
            .args(["components", "setup", "--input"])
            .arg(home.path())
            .output()
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    assert_eq!(call()["error"]["code"], "COMPONENT_SOURCE");
    let root = home
        .path()
        .join("Library/Application Support/com.podcasteditor.desktop/components");
    let installed = root.join("speech-test");
    std::fs::create_dir_all(&installed).unwrap();
    for f in [
        "podcast-speech",
        "libonnxruntime.dylib",
        "libsherpa-onnx-c-api.dylib",
        "model.int8.onnx",
        "tokens.txt",
        "align.onnx",
        "vad.onnx",
    ] {
        std::fs::write(installed.join(f), b"existing").unwrap();
    }
    std::fs::write(root.join("speech.active"), "speech-test").unwrap();
    let result = call();
    assert!(
        result["error"]["message"]
            .as_str()
            .unwrap()
            .contains("智能标点")
    );
    assert!(installed.exists());
}

#[test]
fn model_rows_recognize_legacy_files_and_remove_only_one_model() {
    let home = tempfile::tempdir().unwrap();
    let call = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env("HOME", home.path())
            .arg("components")
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let root = home
        .path()
        .join("Library/Application Support/com.podcasteditor.desktop/components");
    let legacy = root.join("speech-old");
    std::fs::create_dir_all(&legacy).unwrap();
    for name in [
        "podcast-speech",
        "libonnxruntime.dylib",
        "libsherpa-onnx-c-api.dylib",
        "model.int8.onnx",
        "tokens.txt",
        "align.onnx",
        "vad.onnx",
    ] {
        std::fs::write(legacy.join(name), b"old").unwrap();
    }
    std::fs::write(root.join("speech.active"), "speech-old").unwrap();
    let list = call(&["list"]);
    let models = list["result"]["models"].as_array().unwrap();
    assert_eq!(models.len(), 6);
    assert!(models[..4].iter().all(|m| m["installed"] == true));
    assert_eq!(
        call(&["remove", "--id", "runtime"])["error"]["code"],
        "COMPONENT_DEPENDENCY"
    );
    let result = call(&["remove", "--id", "vad"]);
    assert_eq!(result["result"]["items"][0]["installed"], false);
    assert!(!legacy.join("vad.onnx").exists());
    assert!(legacy.join("align.onnx").exists());
    assert_eq!(
        call(&[
            "inspect",
            "--id",
            "align",
            "--input",
            home.path().to_str().unwrap()
        ])["error"]["code"],
        "COMPONENT_SOURCE"
    );
}

#[test]
fn repair_checks_the_signed_source_and_runtime_is_required_for_individual_models() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env("HOME", home.path())
            .arg("components")
            .args(args)
            .arg("--input")
            .arg(home.path())
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert_eq!(run(&["repair"])["error"]["code"], "COMPONENT_SOURCE");
    for id in ["sensevoice", "align", "vad", "punctuate"] {
        assert_eq!(
            run(&["install", "--id", id])["error"]["code"],
            "COMPONENT_DEPENDENCY"
        );
    }
    assert_eq!(
        run(&["install", "--id", "media"])["error"]["code"],
        "COMPONENT_SOURCE"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn online_setup_pause_has_a_separate_cli_target() {
    let home = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .env("HOME", home.path())
        .args(["components", "pause", "--id", "setup"])
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{reply}");
    let root = home
        .path()
        .join("Library/Application Support/com.podcasteditor.desktop/components");
    assert!(root.join("setup.pause").is_file());
    assert!(!root.join("runtime.pause").exists());
}

#[test]
#[cfg(target_os = "macos")]
fn native_profile_commands_reject_untrusted_sources_and_override() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |override_config: bool, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_podcastctl"));
        cmd.env("HOME", tmp.path())
            .env_remove("PODCAST_SPEECH_CONFIG");
        if override_config {
            cmd.env("PODCAST_SPEECH_CONFIG", tmp.path().join("not-read"));
        }
        serde_json::from_slice::<Value>(&cmd.args(args).output().unwrap().stdout).unwrap()
    };
    let empty = run(false, &["components", "profiles"]);
    assert_eq!(
        empty["result"]["profiles"],
        serde_json::json!([]),
        "{empty}"
    );
    assert_eq!(
        run(true, &["components", "profiles"])["result"]["override"],
        true
    );
    assert_eq!(
        run(true, &["components", "select", "--id", "auto"])["error"]["code"],
        "PROFILE_OVERRIDE"
    );
    for args in [
        &["components", "select", "--id", "../../unknown"][..],
        &["components", "select", "--id", "auto", "--input", "/custom"],
        &["components", "profiles", "--input", "/custom"],
    ] {
        assert_eq!(run(false, args)["error"]["code"], "PROFILE_ARGUMENT");
    }
    assert!(
        !tmp.path()
            .join("Library/Application Support/com.podcasteditor.desktop/components/native-profile")
            .exists()
    );
}

#[test]
fn python_choice_requires_local_runtime_and_respects_explicit_config() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().canonicalize().unwrap();
    let dir = path.join("Library/Application Support/com.podcasteditor.desktop/components");
    std::fs::create_dir_all(&dir).unwrap();
    let run = |explicit: bool, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_podcastctl"));
        cmd.env("HOME", &path)
            .env_remove("PODCAST_SPEECH_CONFIG")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("APPDATA");
        if explicit {
            cmd.env("PODCAST_SPEECH_CONFIG", path.join("absent.json"));
        }
        serde_json::from_slice::<Value>(&cmd.args(args).output().unwrap().stdout).unwrap()
    };
    let select = ["components", "select", "--id", "python"];
    let info = run(false, &["components", "profiles"]);
    assert_eq!(info["result"]["python"]["available"], false);
    assert!(info["result"]["python"]["reason"].is_string());
    assert_eq!(run(false, &select)["error"]["code"], "PROFILE_UNAVAILABLE");
    assert_eq!(run(true, &select)["error"]["code"], "PROFILE_OVERRIDE");
    assert!(!dir.join("native-profile").exists());
}
