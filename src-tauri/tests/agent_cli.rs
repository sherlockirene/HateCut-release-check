use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Output},
};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .args(args)
        .output()
        .unwrap()
}
fn text(args: &[&str]) -> String {
    let output = cli(args);
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn help_progressively_discloses_agent_commands_without_a_project() {
    let root = text(&["--help"]);
    assert!(root.starts_with(&format!(
        "{} · podcastctl",
        podcast_desktop_lib::product_name()
    )));
    assert!(root.contains("document patch") && root.contains("help advanced"));
    assert!(!root.contains("wave play-series"));
    let patch = text(&["--project", "absent.podedit", "document", "patch", "--help"]);
    assert!(patch.contains("--apply-plan") && patch.contains("followedBy"));
    assert!(!patch.contains("wave play-series"));
    assert!(text(&["help", "advanced"]).contains("speech"));
    assert!(text(&["wave", "play-series", "--help"]).contains("--follow-latest"));
}

fn agent(home: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .args(args)
        .output()
        .unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.success(), reply["ok"] == true, "{reply}");
    reply
}

#[test]
fn installs_the_bundled_skill_and_cli_for_use_outside_the_source_checkout() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        agent(home.path(), &["agent", "status"])["result"]["connected"],
        false
    );
    let installed = agent(home.path(), &["agent", "install"]);
    assert_eq!(installed["result"]["connected"], true, "{installed}");
    assert!(installed["result"]["buildId"].is_string());
    assert_eq!(installed["result"]["compatible"], true);
    let binary = Path::new(installed["result"]["cliPath"].as_str().unwrap());
    let skill = Path::new(installed["result"]["skillPath"].as_str().unwrap());
    assert!(skill.join("SKILL.md").is_file());
    for entry in std::fs::read_dir(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../skills/podcast-edit/references"
    ))
    .unwrap()
    {
        let source = entry.unwrap();
        assert_eq!(
            std::fs::read(source.path()).unwrap(),
            std::fs::read(skill.join("references").join(source.file_name())).unwrap()
        );
    }
    let installed_bytes = std::fs::read(binary).unwrap();
    std::fs::write(binary, b"unexpected build").unwrap();
    assert_eq!(
        agent(home.path(), &["agent", "status"])["result"]["compatible"],
        false
    );
    assert_eq!(
        agent(home.path(), &["agent", "install"])["error"]["code"],
        "AGENT_INSTALL_CONFLICT"
    );
    std::fs::write(binary, installed_bytes).unwrap();
    let output = Command::new(binary)
        .current_dir(home.path())
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).starts_with("podcastctl ")
    );
    let project = home.path().join("测试 工程.podedit");
    let project = project.to_str().unwrap();
    assert!(
        cli(&["--project", project, "project", "create"])
            .status
            .success()
    );
    let handoff = agent(home.path(), &["agent", "handoff", "--project", project]);
    let prompt = handoff["result"]["prompt"].as_str().unwrap();
    assert!(prompt.contains("$podcast-edit") && prompt.contains(project));
    assert_eq!(
        agent(home.path(), &["agent", "install"])["result"]["connected"],
        true
    );
    std::fs::write(skill.join("SKILL.md"), "# user-owned edits").unwrap();
    assert_eq!(
        agent(home.path(), &["agent", "install"])["error"]["code"],
        "AGENT_INSTALL_CONFLICT"
    );
    assert_eq!(
        std::fs::read_to_string(skill.join("SKILL.md")).unwrap(),
        "# user-owned edits"
    );
}

#[test]
fn help_examples_round_trip_through_a_complete_local_edit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = root.join("episode.podedit");
    let audio = root.join("episode.wav");
    let raw = root.join("input.json");
    let wav = root.join("excerpt.wav");
    let master = root.join("episode-final.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=1:sample_rate=48000"
            ])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    let original = std::fs::read(&audio).unwrap();
    let run = |args: &[&str]| {
        let mut command = vec!["--project", project.to_str().unwrap()];
        command.extend_from_slice(args);
        let reply: Value = serde_json::from_slice(&cli(&command).stdout).unwrap();
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        reply["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", audio.to_str().unwrap()]);
    std::fs::write(
        &raw,
        r#"{"words":[
        {"id":"one","text":"欢迎收听","startUs":0,"endUs":180000},
        {"id":"two","text":"我我","startUs":200000,"endUs":350000},
        {"id":"three","text":"觉得","startUs":380000,"endUs":500000},
        {"id":"four","text":"指定原话","startUs":520000,"endUs":780000}
    ]}"#,
    )
    .unwrap();
    run(&[
        "track",
        "put-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--input",
        raw.to_str().unwrap(),
    ]);
    assert!(
        run(&["document", "read"])["paragraphs"][0]["text"]
            .as_str()
            .unwrap()
            .contains("我我")
    );
    assert_eq!(
        run(&["document", "find", "--text", "重复的原话"])["matches"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let example = |command| {
        let help = text(&["document", command, "--help"]);
        let line = help
            .lines()
            .find(|line| line.starts_with("{"))
            .expect("JSON in help");
        let mut input: Value = serde_json::from_str(line).unwrap();
        let info = run(&["document", "info"]);
        input["baseRevision"] = info["revision"].clone();
        input["baseChange"] = info["change"].clone();
        std::fs::write(&raw, input.to_string()).unwrap();
    };
    let input = raw.to_str().unwrap();
    example("organize");
    let before = run(&["document", "info"]);
    let audio_revision = run(&["timeline", "document"])["audioRevision"].clone();
    let page = run(&["document", "read", "--max-chars", "4"]);
    let cursor = page["nextCursor"].as_str().unwrap();
    let mut pending: Value = serde_json::from_slice(&std::fs::read(&raw).unwrap()).unwrap();
    pending["operations"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "op":"add_mark","at":{"quote":"我我"},"kind":"quote","note":"首轮选材"
        }));
    let debug_profile = tempfile::tempdir().unwrap();
    let progress = |args: &[&str]| {
        let mut command = vec!["--project", project.to_str().unwrap(), "agent", "progress"];
        command.extend_from_slice(args);
        agent(debug_profile.path(), &command)
    };
    let progress_path = root.join("progress.json");
    let mut note = serde_json::json!({"revision":before["revision"],"change":before["change"],
        "stage":"reading","nextCursor":cursor,"maxChars":4});
    let save = |note: &Value| {
        std::fs::write(&progress_path, note.to_string()).unwrap();
        assert_eq!(
            progress(&["--input", progress_path.to_str().unwrap()])["ok"],
            true
        );
    };
    save(&note);
    let restored = progress(&[])["result"]["notes"].clone();
    assert_ne!(
        run(&[
            "document",
            "read",
            "--max-chars",
            "4",
            "--cursor",
            restored["nextCursor"].as_str().unwrap()
        ])["paragraphs"],
        page["paragraphs"]
    );
    note["stage"] = "ready_to_organize".into();
    note["batch"] = serde_json::json!({"id":"read-pass-one","input":pending});
    save(&note);
    let recovered = progress(&[])["result"]["notes"]["batch"].clone();
    let id = recovered["id"].as_str().unwrap();
    let receipt = || run(&["timeline", "operation", "--id", id]);
    assert!(receipt().is_null());
    let mut invalid = recovered["input"].clone();
    invalid["operations"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "op":"add_mark","at":{"quote":"此处原稿并不存在"},"kind":"quote"
        }));
    std::fs::write(&raw, invalid.to_string()).unwrap();
    let submit = || -> Value {
        serde_json::from_slice(
            &cli(&[
                "--project",
                project.to_str().unwrap(),
                "document",
                "organize",
                "--operation-id",
                id,
                "--input",
                input,
            ])
            .stdout,
        )
        .unwrap()
    };
    assert_eq!(submit()["error"]["code"], "UNKNOWN_RANGE");
    assert!(receipt().is_null());
    assert_eq!(run(&["document", "info"]), before);
    std::fs::write(&raw, recovered["input"].to_string()).unwrap();
    let applied = submit();
    assert_eq!(applied["ok"], true, "{applied}");
    assert_eq!(receipt(), applied["result"]);
    assert_eq!(applied["result"]["audioRevision"], audio_revision);
    assert_eq!(submit(), applied);
    assert_eq!(progress(&[])["result"]["stale"], true);
    assert_eq!(run(&["document", "info"])["markCount"], 1);
    invalid = recovered["input"].clone();
    invalid["operations"][0]["title"] = "修改批次".into();
    std::fs::write(&raw, invalid.to_string()).unwrap();
    assert_eq!(submit()["error"]["code"], "OPERATION_ID_CONFLICT");
    assert!(run(&["outline", "read"]).to_string().contains("开场"));
    let info = run(&["document", "info"]);
    assert_eq!(info["durationMs"], 1000);
    assert_eq!(info["alignment"]["totalUnits"], 4);
    let make = |ops: Value| {
        std::fs::write(&raw,serde_json::json!({"baseRevision":info["revision"],"baseChange":info["change"],"operations":ops}).to_string()).unwrap()
    };
    make(serde_json::json!([
        {"op":"delete","at":{"quote":"我"}},
        {"op":"delete","at":{"quote":"欢迎"}},
        {"op":"delete","at":{"from":{"quote":"我我"},"through":{"quote":"觉得"}}}
    ]));
    let report = run(&["document", "patch", "--input", input, "--check"]);
    let brief = run(&["document", "patch", "--input", input, "--check", "--brief"]);
    assert!(brief.get("changes").is_none());
    assert_eq!(brief["issues"], report["issues"]);
    assert_eq!(report["blocked"], 2);
    assert_eq!(report["issues"][0]["code"], "AMBIGUOUS_TEXT");
    assert_eq!(report["issues"][1]["code"], "ALIGNMENT_REQUIRED");
    assert_eq!(report["changes"][0]["original"], "我我觉得");
    assert_eq!(report["changes"][0]["right"], "指定原话");
    assert!(report["plan"].is_null());
    assert_eq!(run(&["document", "info"]), info);
    make(serde_json::json!([{"op":"split_paragraph","at":{"quote":"觉得","precededBy":"我我"}}]));
    run(&["document", "organize", "--input", input]);
    let info = run(&["document", "info"]);
    assert_eq!(info["paragraphCount"], 2);
    let span = serde_json::json!({"from":{"quote":"我我"},"through":{"quote":"觉得"}});
    let command = |ops: Value| {
        std::fs::write(&raw,serde_json::json!({"baseRevision":info["revision"],"baseChange":info["change"],"operations":ops}).to_string()).unwrap()
    };
    command(serde_json::json!([{"op":"move","at":span,"before":{"quote":"欢迎收听"}}]));
    let moved = run(&["document", "patch", "--input", input]);
    assert_eq!(moved["changes"][0]["original"], "我我觉得");
    assert_eq!(moved["changes"][0]["joins"].as_array().unwrap().len(), 3);
    assert_eq!(moved["beforeMs"], moved["afterMs"]);
    std::fs::write(
        &raw,
        serde_json::json!({"baseRevision":info["revision"],"baseChange":info["change"],"at":span})
            .to_string(),
    )
    .unwrap();
    let clip = root.join("span.wav");
    assert_eq!(
        run(&[
            "document",
            "export",
            "--input",
            input,
            "--output",
            clip.to_str().unwrap()
        ])["sampleCount"],
        14400
    );
    command(serde_json::json!([{"op":"add_mark","at":span,"kind":"quote"}]));
    run(&["document", "organize", "--input", input]);
    let after = run(&["document", "info"]);
    assert_eq!(after["markCount"], 2);
    std::fs::write(&raw, recovered["input"].to_string()).unwrap();
    assert_eq!(submit(), applied);
    assert_eq!(run(&["document", "info"]), after);
    example("patch");
    let preview = run(&["document", "patch", "--input", input]);
    assert_eq!(preview["applied"], false);
    let brief = run(&["document", "patch", "--input", input, "--brief"]);
    assert_eq!(brief["plan"], preview["plan"]);
    assert_eq!(brief["changes"][0]["joins"], preview["changes"][0]["joins"]);
    assert!(brief["changes"][0].get("diff").is_none());
    assert_eq!(preview["afterMs"], 850);
    let plan = preview["plan"].as_str().unwrap();
    run(&["document", "patch", "--input", input, "--apply-plan", plan]);
    let edited = run(&["document", "read"]);
    assert!(
        !edited["paragraphs"][0]["text"]
            .as_str()
            .unwrap()
            .contains("我我")
    );
    example("export");
    run(&[
        "document",
        "export",
        "--input",
        input,
        "--output",
        wav.to_str().unwrap(),
    ]);
    let exported = run(&[
        "timeline",
        "export",
        "--base-revision",
        &edited["revision"].to_string(),
        "--output",
        master.to_str().unwrap(),
    ]);
    assert_eq!(exported["sampleCount"], 40_800);
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=time_base,duration_ts",
            "-of",
            "json",
        ])
        .arg(&master)
        .output()
        .unwrap();
    assert!(probe.status.success(), "{probe:?}");
    let stream = &serde_json::from_slice::<Value>(&probe.stdout).unwrap()["streams"][0];
    assert_eq!(stream["time_base"], "1/48000");
    assert_eq!(stream["duration_ts"], 40_800); // 1 s minus the 150 ms repeated word.
    assert!(
        std::fs::read(audio).unwrap() == original,
        "source was modified"
    );
    assert!(std::fs::metadata(wav).unwrap().len() > 44);
}

#[test]
fn current_never_guesses_and_identity_guards_writes() {
    let home = tempfile::tempdir().unwrap();
    let call = |args: &[&str]| agent(home.path(), args);
    let current = || call(&["project", "current"]);
    assert_eq!(current()["result"]["projects"], serde_json::json!([]));
    let file = home.path().join("active.podedit");
    let path = file.to_str().unwrap();
    call(&["--project", path, "project", "create"]);
    let reply = call(&[
        "--project",
        path,
        "--project-id",
        "wrong",
        "snapshot",
        "create",
        "--text",
        "test",
    ]);
    assert_eq!(reply["error"]["code"], "PROJECT_CHANGED");
}

#[test]
fn debug_session_binding_is_project_scoped_and_idempotent() {
    let profile = tempfile::tempdir().unwrap();
    let project = profile.path().join("debug.podedit");
    let path = project.to_str().unwrap();
    agent(profile.path(), &["project", "create", "--project", path]);
    let info = agent(profile.path(), &["document", "info", "--project", path]);
    let project_id = info["result"]["projectId"].as_str().unwrap();
    let session = "10000000-1111-4222-8333-444444444440";
    let bind = |project_id, reference| {
        agent(
            profile.path(),
            &[
                "agent",
                "bind-session",
                "--project",
                path,
                "--project-id",
                project_id,
                "--thread",
                reference,
            ],
        )
    };
    assert_eq!(
        bind("wrong-project", session)["error"]["code"],
        "PROJECT_CHANGED"
    );
    let automatic = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .env("HOME", profile.path())
        .env("USERPROFILE", profile.path())
        .env("CODEX_THREAD_ID", session)
        .args([
            "agent",
            "bind-session",
            "--project",
            path,
            "--project-id",
            project_id,
        ])
        .output()
        .unwrap();
    let automatic: Value = serde_json::from_slice(&automatic.stdout).unwrap();
    assert_eq!(automatic["result"]["threadId"], session);
    let link = format!("thread://{session}?hostId=local");
    assert_eq!(bind(project_id, &link)["result"]["threadId"], session);
    assert_eq!(bind(project_id, session)["result"]["threadId"], session);
    assert_eq!(
        bind(project_id, "../invalid")["error"]["code"],
        "INVALID_CODEX_THREAD"
    );
    let directory = profile
        .path()
        .join(".local/share/podcast-desktop/agent/debug-sessions")
        .join(project_id);
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 1);
    assert_eq!(
        agent(profile.path(), &["document", "info", "--project", path]),
        info
    );
}

#[test]
fn local_notes_are_versioned_and_do_not_edit_the_project() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("notes.podedit");
    let notes = home.path().join("notes.json");
    let call = |args: &[&str]| {
        let mut cmd = vec!["--project", project.to_str().unwrap()];
        cmd.extend_from_slice(args);
        agent(home.path(), &cmd)
    };
    let first = call(&["project", "create"]);
    let mut payload = serde_json::json!({"revision":first["result"]["revision"],"change":first["result"]["change"],"next":"第二章"});
    std::fs::write(&notes, payload.to_string()).unwrap();
    let save = || call(&["agent", "progress", "--input", notes.to_str().unwrap()]);
    assert_eq!(save()["ok"], true);
    assert_eq!(
        call(&["agent", "progress"])["result"]["notes"]["next"],
        "第二章"
    );
    assert_eq!(call(&["project", "status"]), first);
    payload["revision"] = 999.into();
    std::fs::write(&notes, payload.to_string()).unwrap();
    assert_eq!(save()["error"]["code"], "STALE_TEXT_RANGE");
}

#[test]
fn partial_quote_alignment_only_refines_the_selected_cue() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let audio = root.join("source.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=mono",
                "-t",
                "1"
            ])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    let project = root.join("episode.podedit");
    let file = root.join("input.json");
    let adapter = root.join("align.py");
    std::fs::write(&adapter,r#"import sys,json
for line in sys.stdin:
    t=json.loads(line)
    assert ''.join(t['units'])=='今天很好'
    print(json.dumps({'items':[dict(text=c,startMs=i*50,endMs=(i+1)*50) for i,c in enumerate(t['units'])]}), flush=True)
"#).unwrap();
    let profile = serde_json::json!({"program":"python3","args":["-u",adapter],"model":"fixture"});
    let config = root.join("model.json");
    std::fs::write(
        &config,
        serde_json::json!({"align":profile,"transcribe":profile}).to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let reply = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .arg("--project")
            .arg(&project)
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .output()
            .unwrap();
        let response: Value = serde_json::from_slice(&reply.stdout).unwrap();
        assert_eq!(response["ok"], true, "{response}");
        response["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", audio.to_str().unwrap()]);
    let srt = root.join("input.srt");
    std::fs::write(&srt,"1\n00:00:00,020 --> 00:00:00,240\n今天很好\n\n2\n00:00:00,400 --> 00:00:00,900\n明天再见\n").unwrap();
    run(&[
        "track",
        "import-srt",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--input",
        srt.to_str().unwrap(),
    ]);
    let before = run(&["document", "info"]);
    std::fs::write(&file, r#"{"quote":"很好"}"#).unwrap();
    let after = run(&["document", "align", "--input", file.to_str().unwrap()]);
    assert_eq!(after["alignment"]["characterTimedUnits"], 4);
    assert_eq!(after["alignment"]["remainingUnits"], 1);
    assert_eq!(before["durationMs"], after["durationMs"]);
    assert_eq!(before["charCount"], after["charCount"]);
}

#[test]
fn version_tree_restores_only_its_own_agent_progress() {
    let profile = tempfile::tempdir().unwrap();
    let project = profile.path().join("branches.podedit");
    let input_path = profile.path().join("notes.json");
    let call = |args: &[&str]| {
        let mut command = vec!["--project", project.to_str().unwrap()];
        command.extend_from_slice(args);
        let response = agent(profile.path(), &command);
        assert!(response["ok"] == true, "{args:?}: {response}");
        response["result"].clone()
    };
    call(&["project", "create"]);
    let root = call(&["snapshot", "create", "--text", "转写完成"]);
    let id = |node: &Value| node["id"].to_string();
    let notes = || call(&["agent", "progress"])["notes"].clone();
    let write = |message: &str| {
        let info = call(&["document", "info"]);
        std::fs::write(
            &input_path,
            serde_json::json!({
                "revision":info["revision"],"change":info["change"],"next":message
            })
            .to_string(),
        )
        .unwrap();
        call(&["agent", "progress", "--input", input_path.to_str().unwrap()]);
    };
    let restore = |node: &Value| {
        let revision = call(&["document", "info"])["revision"].to_string();
        call(&[
            "snapshot",
            "restore",
            "--id",
            &id(node),
            "--base-revision",
            &revision,
        ]);
    };
    write("分支甲的下一页");
    let a = call(&["snapshot", "create", "--text", "甲"]);
    assert_eq!(a["parentId"], root["id"]);
    restore(&root);
    assert!(notes().is_null());
    write("分支乙的下一页");
    let b = call(&["snapshot", "create", "--text", "乙"]);
    assert_eq!(b["parentId"], root["id"]);
    restore(&a);
    assert_eq!(notes()["next"], "分支甲的下一页");
    restore(&b);
    assert_eq!(notes()["next"], "分支乙的下一页");
    assert_eq!(call(&["snapshot", "list"]).as_array().unwrap().len(), 3);
    let before = call(&["document", "info"]);
    call(&["snapshot", "rename", "--id", &id(&b), "--text", "乙 · 粗剪"]);
    assert_eq!(call(&["document", "info"]), before);
    let tree = call(&["snapshot", "list"]);
    assert_eq!(tree[0]["name"], "乙 · 粗剪");
    assert_eq!(tree[0]["active"], true);
    write("尚未保存的工作");
    restore(&root);
    assert!(notes().is_null());
    let tree = call(&["snapshot", "list"]);
    assert_eq!(tree.as_array().unwrap().len(), 4);
    assert_eq!(tree[0]["parentId"], b["id"]);
    restore(&tree[0]);
    assert_eq!(notes()["next"], "尚未保存的工作");
}

#[test]
fn version_restore_adopts_matching_legacy_notes_and_refreshes_debug_json() {
    let profile = tempfile::tempdir().unwrap();
    let project = profile.path().join("legacy.podedit");
    let call = |args: &[&str]| {
        let mut command = vec!["--project", project.to_str().unwrap()];
        command.extend_from_slice(args);
        let response = agent(profile.path(), &command);
        assert!(response["ok"] == true, "{args:?}: {response}");
        response["result"].clone()
    };
    call(&["project", "create"]);
    let empty = call(&["snapshot", "create", "--text", "早期版本"]);
    let info = call(&["document", "info"]);
    let directory = profile
        .path()
        .join(".local/share/podcast-desktop/agent/progress");
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join(format!("{}.json", info["projectId"].as_str().unwrap()));
    let legacy = serde_json::json!({
        "revision":info["revision"],"change":info["change"],"next":"旧版进度"
    });
    std::fs::write(&file, legacy.to_string()).unwrap();
    let saved = call(&["snapshot", "create", "--text", "包含旧进度"]);
    let restore = |node: &Value| {
        let revision = call(&["document", "info"])["revision"].to_string();
        call(&[
            "snapshot",
            "restore",
            "--id",
            &node["id"].to_string(),
            "--base-revision",
            &revision,
        ]);
    };
    restore(&empty);
    assert!(!file.exists());
    std::fs::write(&file, legacy.to_string()).unwrap();
    assert!(call(&["agent", "progress"])["notes"].is_null());
    restore(&saved);
    let exported: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(exported, legacy);
    let progress = call(&["agent", "progress"]);
    assert_eq!(progress["notes"], legacy);
    assert_eq!(progress["stale"], true);
}

#[test]
fn skill_upgrade_removes_owned_obsolete_references_and_preserves_customized_ones() {
    use sha2::{Digest, Sha256};
    let profile = tempfile::tempdir().unwrap();
    let installed = agent(profile.path(), &["agent", "install"]);
    assert_eq!(installed["ok"], true);
    let skill = Path::new(installed["result"]["skillPath"].as_str().unwrap());
    let manifest_path = profile
        .path()
        .join(".local/share/podcast-desktop/agent/installation.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    let owned = "references/reading.md";
    let custom = "references/organization.md";
    let original = b"Previously installed reference";
    let digest: [u8; 32] = Sha256::digest(original).into();
    for name in [owned, custom] {
        manifest["skill"][name] = serde_json::json!(digest);
    }
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();
    std::fs::write(skill.join(owned), original).unwrap();
    std::fs::write(skill.join(custom), b"User notes").unwrap();
    assert_eq!(agent(profile.path(), &["agent", "install"])["ok"], true);
    assert!(!skill.join(owned).exists());
    assert_eq!(std::fs::read(skill.join(custom)).unwrap(), b"User notes");
}

#[test]
fn project_cli_activity_records_fast_commands_without_session_binding() {
    use std::fs;

    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("activity.podedit");
    let path = project.to_str().unwrap();
    assert_eq!(
        agent(home.path(), &["--project", path, "project", "create"])["ok"],
        true
    );

    for (thread, action) in [
        (None, ["document", "info"]),
        (
            Some("00000000-0000-0000-0000-000000000001"),
            ["document", "read"],
        ),
        (
            Some("00000000-0000-0000-0000-000000000002"),
            ["document", "organize"],
        ),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_podcastctl"));
        command
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env_remove("CODEX_THREAD_ID");
        if let Some(id) = thread {
            command.env("CODEX_THREAD_ID", id);
        }
        let output = command
            .args(["--project", path])
            .args(action)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["schemaVersion"], 1);
        assert_eq!(reply["ok"], action[1] != "organize");
    }

    let root = home
        .path()
        .join(".local/share/podcast-desktop/agent/activity");
    let projects = fs::read_dir(root)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(projects.len(), 1);
    let records = fs::read_dir(projects[0].path())
        .unwrap()
        .map(|entry| {
            serde_json::from_slice::<Value>(&fs::read(entry.unwrap().path()).unwrap()).unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(records.len(), 3);
    let get = |command| {
        records
            .iter()
            .find(|record| record["command"] == command)
            .unwrap()
    };
    assert_eq!(get("document info")["source"], "cli");
    assert_eq!(get("document read")["source"], "codex");
    assert_eq!(get("document read")["status"], "complete");
    assert_eq!(get("document organize")["errorCode"], "ARGUMENT_REQUIRED");
    assert!(
        records
            .iter()
            .all(|record| record.get("threadId").is_none())
    );
}

#[cfg(unix)]
#[test]
fn killing_a_real_cli_call_releases_its_activity_lock() {
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };

    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("interrupted.podedit");
    let path = project.to_str().unwrap();
    assert_eq!(
        agent(home.path(), &["--project", path, "project", "create"])["ok"],
        true
    );
    let fifo = home.path().join("blocked-input");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let mut call = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .args(["--project", path, "document", "organize", "--input"])
        .arg(&fifo)
        .spawn()
        .unwrap();
    let project_id = podcast_desktop_lib::agent::identity(&project).unwrap();
    let dir = home
        .path()
        .join(".local/share/podcast-desktop/agent/activity")
        .join(project_id);
    let deadline = Instant::now() + Duration::from_secs(10);
    let running = loop {
        let record = fs::read_dir(&dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "json"));
        if let Some(record) = record {
            let lock = fs::File::open(record.with_extension("lock")).unwrap();
            let status: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
            break Some((lock, status));
        }
        if Instant::now() >= deadline || call.try_wait().unwrap().is_some() {
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let held = running.as_ref().is_some_and(|(lock, status)| {
        status["status"] == "running"
            && matches!(lock.try_lock_shared(), Err(fs::TryLockError::WouldBlock))
    });
    let _ = call.kill();
    let _ = call.wait();
    assert!(
        held,
        "the CLI must publish activity before blocking on input"
    );
    running.unwrap().0.try_lock_shared().unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn agent_installs_media_pair_and_protects_local_changes() {
    use std::fs;
    let home = tempfile::tempdir().unwrap();
    let bundle = tempfile::tempdir().unwrap();
    let cli = bundle.path().join("podcastctl");
    fs::copy(env!("CARGO_BIN_EXE_podcastctl"), &cli).unwrap();
    let pair = bundle.path().join("PodcastMedia");
    fs::create_dir(&pair).unwrap();
    let install = || {
        let output = Command::new(&cli)
            .env("HOME", home.path())
            .args(["agent", "install"])
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    fs::write(pair.join("ffmpeg"), "first").unwrap();
    assert_eq!(install()["error"]["code"], "AGENT_CLI_MISSING");
    fs::write(pair.join("ffprobe"), "probe").unwrap();
    let result = install();
    let installed =
        Path::new(result["result"]["cliPath"].as_str().unwrap()).with_file_name("PodcastMedia");
    assert_eq!(fs::read(installed.join("ffprobe")).unwrap(), b"probe");
    fs::write(pair.join("ffmpeg"), "second").unwrap();
    assert_eq!(install()["ok"], true);
    assert_eq!(fs::read(installed.join("ffmpeg")).unwrap(), b"second");
    fs::write(installed.join("ffprobe"), "custom").unwrap();
    assert_eq!(install()["error"]["code"], "AGENT_INSTALL_CONFLICT");
    assert_eq!(fs::read(installed.join("ffprobe")).unwrap(), b"custom");
}
