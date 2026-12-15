#[test]
fn manuscript_queries_and_organization_use_the_shared_timeline() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    mix_fixture(&source);
    let mono = dir.path().join("mono.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=320:duration=0.4:sample_rate=48000"
            ])
            .arg(&mono)
            .status()
            .unwrap()
            .success()
    );
    let db = dir.path().join("main.sqlite");
    let input = dir.path().join("operation.json");
    let run = |args: &[&str]| {
        let mut all = vec!["--project", db.to_str().unwrap()];
        all.extend(args);
        cli(&all)
    };
    let input = input.to_str().unwrap();
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", source.to_str().unwrap()])["ok"],
        true
    );
    assert_eq!(
        run(&["asset", "add", "--input", mono.to_str().unwrap()])["ok"],
        true
    );
    std::fs::write(
        input,
        r#"{"words":[{"id":"w1","text":"你好","startUs":0,"endUs":100000}]}"#,
    )
    .unwrap();
    assert_eq!(
        run(&[
            "track",
            "put-document",
            "--asset",
            "asset-1",
            "--stream",
            "0",
            "--input",
            input
        ])["ok"],
        true
    );
    std::fs::write(
        input,
        r#"[
        {"id":"first","sourceId":"asset-1","sourceStartFrame":0,"sourceEndFrame":4800},
        {"id":"repeat","sourceId":"asset-1","sourceStartFrame":0,"sourceEndFrame":4800},
        {"id":"mono","sourceId":"asset-2","sourceStartFrame":0,"sourceEndFrame":4800}]
    "#,
    )
    .unwrap();
    assert_eq!(
        run(&[
            "timeline",
            "compose",
            "--base-revision",
            "1",
            "--input",
            input
        ])["ok"],
        true
    );
    let words = || run(&["timeline", "document"]);
    let info = run(&["document", "info"]);
    assert_eq!(info["result"]["charCount"], 4, "{info}");
    assert_eq!(info["result"]["sectionCount"], 0);
    let first_page = run(&["document", "read", "--max-chars", "1"]);
    assert_eq!(
        first_page["result"]["paragraphs"][0]["text"], "你",
        "{first_page}"
    );
    let cursor = first_page["result"]["nextCursor"].as_str().unwrap();
    let second_page = run(&["document", "read", "--max-chars", "3", "--cursor", cursor]);
    assert_eq!(second_page["result"]["charCount"], 3);
    assert_eq!(second_page["result"]["paragraphs"][0]["text"], "好");
    assert!(second_page["result"]["nextCursor"].is_null());

    let organizer = serde_json::json!({"baseRevision": 2, "baseChange": info["result"]["change"], "operations":[
        {"op":"add_heading","at":{"paragraph":"P1","quote":"你好"},"level":1,"title":"开场"},
        {"op":"split_paragraph","at":{"paragraph":"P2","quote":"你好"}},
        {"op":"add_mark","at":{"paragraph":"P2","quote":"你好"},"kind":"quote"}
    ]});
    std::fs::write(input, organizer.to_string()).unwrap();
    let organized = run(&["document", "organize", "--input", input]);
    assert_eq!(organized["ok"], true, "{organized}");
    assert_eq!(
        run(&["document", "read", "--cursor", cursor])["error"]["code"],
        "STALE_CURSOR"
    );
    assert_eq!(
        run(&["outline", "read"])["result"]["sections"][0]["title"],
        "开场"
    );
    assert_eq!(
        run(&["document", "read", "--section", "S1"])["result"]["charCount"],
        4
    );
    assert_eq!(
        run(&["document", "read", "--mark", "M1"])["result"]["charCount"],
        4
    );
    assert_eq!(
        words()["result"]["words"][0]["heading"],
        serde_json::json!({"title":"开场", "level":1, "summary":null})
    );
    assert_eq!(words()["result"]["words"][1]["paragraphStart"], true);
    let submit = |command: &[&str], mut payload: Value| {
        let latest = run(&["document", "info"]);
        payload["baseRevision"] = latest["result"]["revision"].clone();
        payload["baseChange"] = latest["result"]["change"].clone();
        std::fs::write(input, payload.to_string()).unwrap();
        let mut args = command.to_vec();
        args.extend(["--input", input]);
        run(&args)
    };
    let invalid = submit(
        &["document", "organize"],
        serde_json::json!({"operations":[
            {"op":"update_heading","section":"S1","title":"不该保存"},
            {"op":"add_mark","at":{"paragraph":"P2","quote":"你好"},"kind":"unknown"}
        ]}),
    );
    assert_eq!(invalid["error"]["code"], "INVALID_MARK", "{invalid}");
    assert_eq!(
        run(&["outline", "read"])["result"]["sections"][0]["title"],
        "开场"
    );
    assert_eq!(
        submit(
            &["outline", "update"],
            serde_json::json!({"section":"S1","title":"引入","summary":"一段开场"})
        )["ok"],
        true
    );
    let outline = run(&["outline", "read"]);
    assert_eq!(outline["result"]["sections"][0]["title"], "引入");
    assert_eq!(outline["result"]["sections"][0]["summary"], "一段开场");
    assert_eq!(
        submit(
            &["mark", "update"],
            serde_json::json!({"mark":"M1","note":"留给集锦"})
        )["ok"],
        true
    );
    assert_eq!(
        run(&["mark", "find", "--type", "quote"])["result"]["matches"][0]["note"],
        "留给集锦"
    );
    assert_eq!(
        submit(
            &["paragraph", "join"],
            serde_json::json!({"paragraph":"P2"})
        )["ok"],
        true
    );
    let joined = run(&["document", "read", "--max-chars", "4"]);
    assert_eq!(joined["result"]["paragraphs"][0]["text"], "你好你好");
    let ambiguous = submit(
        &["document", "correct"],
        serde_json::json!({"at":{"paragraph":"P1","quote":"你好"},"text":"您好"}),
    );
    assert_eq!(ambiguous["error"]["code"], "AMBIGUOUS_TEXT");
    assert_eq!(
        submit(
            &["document", "correct"],
            serde_json::json!({"at":{"paragraph":"P1","quote":"你好","followedBy":"你好"},"text":"您好"})
        )["ok"],
        true
    );
    let found = run(&["document", "find", "--text", "您好"]);
    assert_eq!(found["result"]["matches"].as_array().unwrap().len(), 2);
    assert_eq!(
        submit(&["mark", "remove"], serde_json::json!({"mark":"M1"}))["ok"],
        true
    );
    assert_eq!(
        submit(&["outline", "remove"], serde_json::json!({"section":"S1"}))["ok"],
        true
    );
    let final_info = run(&["document", "info"]);
    assert_eq!(final_info["result"]["sectionCount"], 0);
    assert_eq!(final_info["result"]["markCount"], 0);
    assert_eq!(words()["result"]["timeline"]["sampleCount"], 14400);
}

#[test]
fn text_patch_previews_and_commits_as_one_edit_with_visible_traces() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    mix_fixture(&source);
    let db = dir.path().join("patch.sqlite");
    let input = dir.path().join("input.json");
    let run = |args: &[&str]| {
        let mut all = vec!["--project", db.to_str().unwrap()];
        all.extend(args);
        cli(&all)
    };
    let file = input.to_str().unwrap();
    let write = |value: Value| std::fs::write(&input, value.to_string()).unwrap();
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", source.to_str().unwrap()])["ok"],
        true
    );
    write(serde_json::json!({"words":[
        {"id":"a","text":"我也","startUs":0,"endUs":20000},
        {"id":"b","text":"我也","startUs":20000,"endUs":40000},
        {"id":"c","text":"会有情绪","startUs":40000,"endUs":60000},
        {"id":"d","text":"下一段","startUs":60000,"endUs":80000},
        {"id":"e","text":"最后一段","startUs":80000,"endUs":100000}
    ]}));
    assert_eq!(
        run(&[
            "track",
            "put-document",
            "--asset",
            "asset-1",
            "--stream",
            "0",
            "--input",
            file
        ])["ok"],
        true
    );
    let before = run(&["timeline", "document"])["result"].clone();
    let patch = |operations| {
        serde_json::json!({
            "baseRevision":before["revision"],"baseChange":before["change"],"operations":operations
        })
    };
    write(patch(
        serde_json::json!([{"op":"delete","at":{"quote":"我也"}}]),
    ));
    assert_eq!(
        run(&["document", "patch", "--input", file])["error"]["code"],
        "AMBIGUOUS_TEXT"
    );
    write(patch(
        serde_json::json!([{"op":"delete","at":{"quote":"情绪"}}]),
    ));
    assert_eq!(
        run(&["document", "patch", "--input", file])["error"]["code"],
        "ALIGNMENT_REQUIRED"
    );
    let changes = patch(serde_json::json!([
        {"op":"replace","at":{"quote":"我也我也会有情绪"},"target":"我也会有情绪"},
        {"op":"move","at":{"quote":"下一段"},"before":{"quote":"我也会有情绪"},"reason":"先介绍主题"},
        {"op":"delete","at":{"quote":"最后一段"},"reason":"删去重复收尾"}
    ]));
    write(changes.clone());
    let preview = run(&["document", "patch", "--input", file]);
    assert_eq!(preview["ok"], true, "{preview}");
    assert_eq!(preview["result"]["changes"][0]["removed"][0], "我也");
    assert_eq!(preview["result"]["changes"][1]["reason"], "先介绍主题");
    assert_eq!(run(&["timeline", "document"])["result"], before);
    let token = preview["result"]["plan"].as_str().unwrap();
    let applied = run(&["document", "patch", "--input", file, "--apply-plan", token]);
    assert_eq!(applied["ok"], true, "{applied}");
    let projection = run(&["timeline", "document"])["result"].clone();
    let words = projection["words"].as_array().unwrap();
    assert_eq!(
        words
            .iter()
            .map(|word| word["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["下一段", "我也", "会有情绪"]
    );
    assert_eq!(words[1]["wordId"], "b");
    let traces = projection["editTraces"].as_array().unwrap();
    assert_eq!(traces.len(), 3);
    assert!(
        traces
            .iter()
            .any(|item| item["kind"] == "move" && item["text"] == "下一段")
    );
    assert!(
        traces
            .iter()
            .any(|item| item["kind"] == "delete" && item["text"] == "最后一段")
    );
    assert_eq!(
        run(&["document", "patch", "--input", file, "--apply-plan", token])["error"]["code"],
        "VERSION_CONFLICT"
    );
    let export = dir.path().join("words.wav");
    write(serde_json::json!({
        "baseRevision":projection["revision"],"baseChange":projection["change"],
        "at":{"quote":"我也会有情绪"}
    }));
    let rendered = run(&[
        "document",
        "export",
        "--input",
        file,
        "--output",
        export.to_str().unwrap(),
    ]);
    assert_eq!(rendered["ok"], true, "{rendered}");
    assert_eq!(rendered["result"]["sampleCount"], 1920);
    assert!(export.is_file());
    let revision = projection["revision"].to_string();
    assert_eq!(
        run(&["edit", "undo", "--base-revision", &revision])["ok"],
        true
    );
    let undone = run(&["timeline", "document"])["result"].clone();
    assert_eq!(undone["editTraces"], serde_json::json!([]));
    assert_eq!(undone["words"], before["words"]);
    assert_eq!(
        run(&[
            "edit",
            "redo",
            "--base-revision",
            &undone["revision"].to_string()
        ])["ok"],
        true
    );
    assert_eq!(
        run(&["timeline", "document"])["result"]["editTraces"],
        projection["editTraces"]
    );
    let listed = run(&["document", "traces"]);
    assert_eq!(listed["ok"], true, "{listed}");
    let entries = listed["result"]["traces"].as_array().unwrap();
    let moved = entries
        .iter()
        .find(|entry| entry["kind"] == "move")
        .unwrap();
    assert_eq!(moved["reason"], "先介绍主题");
    assert!(moved["fromFrame"].is_u64());
    let deleted = entries
        .iter()
        .find(|entry| entry["reason"] == "删去重复收尾")
        .unwrap();
    let id = deleted["id"].as_str().unwrap();
    let found = run(&["document", "traces", "--id", id]);
    assert_eq!(found["result"]["traces"][0], *deleted);
    let old = entries
        .iter()
        .find(|entry| entry["text"] == "我也")
        .unwrap();
    assert!(old.get("reason").is_none());
    write(serde_json::json!({"op":"restore_delete","deleteId":id}));
    assert_eq!(
        run(&[
            "timeline",
            "edit",
            "--base-revision",
            &listed["result"]["revision"].to_string(),
            "--input",
            file
        ])["ok"],
        true
    );
    let after = run(&["document", "traces"]);
    assert_eq!(after["result"]["traces"].as_array().unwrap().len(), 2);
    assert_eq!(
        run(&["document", "traces", "--id", id])["error"]["code"],
        "TRACE_NOT_FOUND"
    );
    let text = run(&["document", "read"])["result"]["paragraphs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["text"].as_str())
        .collect::<String>();
    assert_eq!(text, "下一段我也会有情绪最后一段");
}

#[test]
fn delete_text_once_refines_and_removes_only_the_selected_repeat() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let source = root.join("source.mkv");
    let project = root.join("project.sqlite");
    let subtitle = root.join("source.srt");
    let selection = root.join("selection.json");
    let adapter = root.join("adapter.py");
    let config = root.join("speech.json");
    let calls = root.join("calls.txt");
    let model_starts = root.join("model-starts.txt");
    mix_fixture(&source);
    std::fs::write(
        &subtitle,
        "1\n00:00:00,020 --> 00:00:00,240\n我也我也会。\n",
    )
    .unwrap();
    std::fs::write(&adapter, r#"
import json, sys, os
with open(os.environ["SPEECH_STARTS"], "a", encoding="utf-8") as starts: starts.write("start\n")
for line in sys.stdin:
    task = json.loads(line)
    with open(os.environ["SPEECH_CALLS"], "a", encoding="utf-8") as calls: calls.write("align\n")
    print(json.dumps({"items":[{"text":x,"startMs":i*40,"endMs":(i+1)*40} for i,x in enumerate(task["units"])]}), flush=True)
"#).unwrap();
    let profile = serde_json::json!({"program":"python3","args":["-u",adapter],"model":"fixture"});
    std::fs::write(
        &config,
        serde_json::json!({"align":profile,"transcribe":profile}).to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", project.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .env("SPEECH_CALLS", &calls)
            .env("SPEECH_STARTS", &model_starts)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let ok = |args: &[&str]| {
        let result = run(args);
        assert_eq!(result["ok"], true, "{args:?}: {result}");
        result["result"].clone()
    };
    ok(&["project", "create"]);
    ok(&["asset", "add", "--input", source.to_str().unwrap()]);
    ok(&[
        "track",
        "import-srt",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--input",
        subtitle.to_str().unwrap(),
    ]);
    let file = selection.to_str().unwrap();
    std::fs::write(&selection, r#"{"quote":"我也"}"#).unwrap();
    assert_eq!(
        run(&["document", "delete-text", "--input", file, "--apply"])["error"]["code"],
        "AMBIGUOUS_TEXT"
    );
    let before = ok(&["timeline", "document"]);
    std::fs::write(
        &selection,
        r#"{"deletions":[{"quote":"我也","followedBy":"会"},{"quote":"我","followedBy":"也我"}]}"#,
    )
    .unwrap();
    let mut warm = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .args([
            "--project",
            project.to_str().unwrap(),
            "speech",
            "run",
            "--keep-warm",
        ])
        .env("PODCAST_SPEECH_CONFIG", &config)
        .env("SPEECH_CALLS", &calls)
        .env("SPEECH_STARTS", &model_starts)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !model_starts.exists()
        && warm.try_wait().unwrap().is_none()
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let warmed = model_starts.exists();
    if !warmed {
        let _ = warm.kill();
        let _ = warm.wait();
    }
    assert!(warmed, "the model should load even with no queued work");
    assert!(!calls.exists(), "prewarming must not infer audio");
    ok(&["speech", "prepare"]);
    let store = podcast_desktop_lib::live::Store::open(&project).unwrap();
    store.speech_playback_busy(true).unwrap();
    std::thread::scope(|threads| {
        let first = threads.spawn(|| ok(&["document", "delete-text", "--input", file]));
        let second = threads.spawn(|| ok(&["document", "delete-text", "--input", file]));
        let connection = rusqlite::Connection::open(&project).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while connection
            .query_row("SELECT COUNT(*) FROM speech_priority", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
            == 0
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert!(
            !calls.exists(),
            "batch work should wait during playback buffering"
        );
        store.speech_playback_busy(false).unwrap();
        assert_eq!(first.join().unwrap()["text"], "我也我");
        assert_eq!(second.join().unwrap()["text"], "我也我");
    });
    assert_eq!(std::fs::read_to_string(&model_starts).unwrap(), "start\n");
    let _ = warm.kill();
    let _ = warm.wait();
    assert_eq!(std::fs::read_to_string(&calls).unwrap(), "align\n");
    std::fs::write(&selection, r#"{"quote":"我也","followedBy":"会"}"#).unwrap();
    ok(&["document", "delete-text", "--input", file]);
    let prepared = ok(&["timeline", "document"]);
    assert_eq!(prepared["audioRevision"], before["audioRevision"]);
    assert_eq!(
        prepared["timeline"]["sampleCount"],
        before["timeline"]["sampleCount"]
    );

    let operation = "delete-repeat-integration";
    let edited_once = ok(&[
        "document",
        "delete-text",
        "--input",
        file,
        "--apply",
        "--operation-id",
        operation,
    ]);
    let committed = ok(&["timeline", "operation", "--id", operation]);
    assert_eq!(committed["revision"], edited_once["revision"]);
    assert_eq!(
        ok(&[
            "document",
            "delete-text",
            "--input",
            file,
            "--apply",
            "--operation-id",
            operation
        ])["revision"],
        edited_once["revision"]
    );
    let changes = ok(&[
        "timeline",
        "changes",
        "--after",
        &prepared["change"].to_string(),
    ]);
    assert_eq!(changes["reset"], false);
    assert_eq!(changes["changes"][0]["revision"], edited_once["revision"]);
    assert_eq!(changes["changes"][0]["remove"].as_array().unwrap().len(), 4);
    assert_eq!(changes["changes"][0]["words"].as_array().unwrap().len(), 2);
    let edited = ok(&["timeline", "document"]);
    let text = |doc: &Value| {
        doc["words"]
            .as_array()
            .unwrap()
            .iter()
            .map(|word| word["text"].as_str().unwrap())
            .collect::<String>()
    };
    assert_eq!(text(&edited), "我也会。");
    let preceding_id = &prepared["words"][0]["id"];
    let following_id = &prepared["words"][4]["id"];
    assert_eq!(&edited["words"][0]["id"], preceding_id);
    assert_eq!(&edited["words"][2]["id"], following_id);
    assert_ne!(edited["words"][2]["clipId"], prepared["words"][4]["clipId"]);
    assert_eq!(edited["editTraces"][0]["text"], "我也");
    assert_eq!(
        edited["timeline"]["sampleCount"].as_u64().unwrap() + 3840,
        before["timeline"]["sampleCount"].as_u64().unwrap()
    );
    assert_eq!(
        edited["revision"].as_u64().unwrap(),
        prepared["revision"].as_u64().unwrap() + 1
    );
    let revision = edited["revision"].to_string();
    let undo = || {
        ok(&[
            "edit",
            "undo",
            "--base-revision",
            &revision,
            "--operation-id",
            "undo-repeat",
        ])
    };
    assert_eq!(undo(), undo());
    let undo_revision = undo()["revision"].to_string();
    let redo = || {
        ok(&[
            "edit",
            "redo",
            "--base-revision",
            &undo_revision,
            "--operation-id",
            "redo-repeat",
        ])
    };
    assert_eq!(redo(), redo());
    let redo_revision = redo()["revision"].to_string();
    assert_eq!(
        ok(&[
            "timeline",
            "changes",
            "--after",
            &undo()["change"].to_string()
        ])["reset"],
        false
    );
    ok(&["edit", "undo", "--base-revision", &redo_revision]);
    let undone = ok(&[
        "timeline",
        "changes",
        "--after",
        &edited["change"].to_string(),
    ]);
    assert_eq!(undone["reset"], false);
    assert_eq!(undone["changes"].as_array().unwrap().len(), 3);
    assert_eq!(undone["changes"][0]["words"].as_array().unwrap().len(), 4);
    let restored = ok(&["timeline", "document"]);
    assert_eq!(text(&restored), "我也我也会。");
    assert_eq!(
        restored["timeline"]["sampleCount"],
        before["timeline"]["sampleCount"]
    );
    std::fs::write(
        &selection,
        r#"{"deletions":[{"quote":"我也","followedBy":"会"},{"quote":"我","followedBy":"也我"}]}"#,
    )
    .unwrap();
    let edited_batch = ok(&["document", "delete-text", "--input", file, "--apply"]);
    assert_eq!(text(&ok(&["timeline", "document"])), "也会。");
    ok(&[
        "edit",
        "undo",
        "--base-revision",
        &edited_batch["revision"].to_string(),
    ]);
    assert_eq!(text(&ok(&["timeline", "document"])), "我也我也会。");
    assert_eq!(std::fs::read_to_string(&calls).unwrap(), "align\n");
    // The UI may still hold the original coarse selection after background refinement.
    let store = podcast_desktop_lib::live::Store::open(&project).unwrap();
    let old_selection = || {
        vec![podcast_desktop_lib::live::TextDeleteSlice {
            id: before["words"][0]["id"].as_str().unwrap().to_owned(),
            text: "我也我也会。".to_owned(),
            from: 2,
            to: 4,
            clip_id: None,
            word_id: None,
        }]
    };
    let plan = store.prepare_text_delete(old_selection()).unwrap();
    let revision = ok(&["timeline", "document"])["revision"].as_u64().unwrap();
    store
        .timeline_edit(
            revision,
            podcast_desktop_lib::timeline::EditCommand::DeleteRanges {
                ranges: vec![podcast_desktop_lib::wave::Range {
                    start: 600,
                    end: 1200,
                }],
            },
        )
        .unwrap();
    store.apply_text_delete(plan, true).unwrap();
    let refreshed = ok(&["timeline", "document"]);
    assert_eq!(text(&refreshed), "我也会。");
    assert_eq!(refreshed["desktopCanUndo"], true);
    store.undo(refreshed["revision"].as_u64().unwrap()).unwrap();
    let revision = ok(&["timeline", "document"])["revision"].as_u64().unwrap();
    store.undo(revision).unwrap();
    let plan = store.prepare_text_delete(old_selection()).unwrap();
    let current = ok(&["timeline", "document"]);
    let word = &current["words"][2];
    let operation = root.join("correction.json");
    std::fs::write(
        &operation,
        serde_json::json!({
            "op":"correct_text", "target":{"clipId":word["clipId"],"wordId":word["wordId"]},
            "expected":"我", "text":"你",
        })
        .to_string(),
    )
    .unwrap();
    ok(&[
        "timeline",
        "edit",
        "--base-revision",
        &current["revision"].to_string(),
        "--input",
        operation.to_str().unwrap(),
    ]);
    let corrected = ok(&["timeline", "document"]);
    assert_eq!(
        store.apply_text_delete(plan, true).err().unwrap().code,
        "STALE_TEXT_RANGE"
    );
    assert_eq!(ok(&["timeline", "document"]), corrected);
}

#[test]
fn restores_one_deleted_interval_without_bringing_back_a_later_cut() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let path = root.join("restore.podedit");
    let media = root.join("test.mkv");
    let input = root.join("operation.json");
    mix_fixture(&media);
    let run = |args: &[&str]| {
        let mut call = vec!["--project", path.to_str().unwrap()];
        call.extend_from_slice(args);
        let reply = cli(&call);
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        reply["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", media.to_str().unwrap()]);
    let edit = |command: Value| {
        let rev = run(&["timeline", "document"])["revision"].to_string();
        std::fs::write(&input, command.to_string()).unwrap();
        run(&[
            "timeline",
            "edit",
            "--base-revision",
            &rev,
            "--input",
            input.to_str().unwrap(),
        ]);
    };
    let initial = run(&["timeline", "document"])["timeline"]["sampleCount"]
        .as_u64()
        .unwrap();
    edit(serde_json::json!({"op":"delete_ranges","ranges":[{"start":1000,"end":2000}]}));
    let trace = run(&["timeline", "document"])["editTraces"][0].clone();
    assert_eq!(trace["canRestore"], true);
    edit(serde_json::json!({"op":"delete_ranges","ranges":[{"start":4000,"end":5000}]}));
    edit(serde_json::json!({"op":"restore_delete","deleteId":trace["deleteId"]}));
    let final_doc = run(&["timeline", "document"]);
    assert_eq!(final_doc["timeline"]["sampleCount"], initial - 1000);
    assert_eq!(final_doc["editTraces"].as_array().unwrap().len(), 1);
}

#[test]
fn restores_legacy_text_cut_when_older_history_matches_its_audio() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let path = root.join("legacy-cut.podedit");
    let media = root.join("test.mkv");
    let input = root.join("edit.json");
    mix_fixture(&media);
    let run = |args: &[&str]| {
        let mut call = vec!["--project", path.to_str().unwrap()];
        call.extend_from_slice(args);
        let reply = cli(&call);
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        reply["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", media.to_str().unwrap()]);
    std::fs::write(
        &input,
        r#"{"words":[{"id":"deleted","text":"介绍了吧，","startUs":40000,"endUs":60000}]}"#,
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
        input.to_str().unwrap(),
    ]);
    let edit = |input_json: Value| {
        let rev = run(&["timeline", "document"])["revision"].to_string();
        std::fs::write(&input, input_json.to_string()).unwrap();
        run(&[
            "timeline",
            "edit",
            "--base-revision",
            &rev,
            "--input",
            input.to_str().unwrap(),
        ]);
    };
    edit(serde_json::json!({"op":"delete_ranges","ranges":[{"start":1920,"end":2880}]}));
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("UPDATE project SET state=json_remove(state,'$.current.draft.main_sequence.edit_traces[0].deletion')", []).unwrap();
    let trace = run(&["timeline", "document"])["editTraces"][0].clone();
    assert_eq!(trace["deleteId"], "legacy-delete-0");
    edit(serde_json::json!({"op":"restore_delete","deleteId":trace["deleteId"]}));
    assert_eq!(
        run(&["document", "read"])["paragraphs"][0]["text"],
        "介绍了吧，"
    );
}

#[test]
fn restores_selected_aligned_text_and_keeps_the_rest_of_the_deletion() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let path = root.join("partial-restore.podedit");
    let media = root.join("test.mkv");
    let input = root.join("edit.json");
    mix_fixture(&media);
    let run = |args: &[&str]| {
        let mut call = vec!["--project", path.to_str().unwrap()];
        call.extend_from_slice(args);
        let reply = cli(&call);
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        reply["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", media.to_str().unwrap()]);
    std::fs::write(
        &input,
        r#"{"words":[
      {"id":"left","text":"甲","startUs":40000,"endUs":60000,"characterTimed":true},
      {"id":"inside","text":"乙","startUs":60000,"endUs":80000,"characterTimed":true},
      {"id":"right","text":"丙","startUs":80000,"endUs":100000,"characterTimed":true}]}"#,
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
        input.to_str().unwrap(),
    ]);
    let edit = |json: Value| {
        let revision = run(&["timeline", "document"])["revision"].to_string();
        std::fs::write(&input, json.to_string()).unwrap();
        run(&[
            "timeline",
            "edit",
            "--base-revision",
            &revision,
            "--input",
            input.to_str().unwrap(),
        ]);
    };
    edit(serde_json::json!({"op":"delete_ranges","ranges":[{"start":1920,"end":4800}]}));
    let cut = run(&["timeline", "document"])["editTraces"][0]["deleteId"].clone();
    edit(serde_json::json!({"op":"restore_delete","deleteId":cut,"selection":{"start":1,"end":2}}));
    let partial = run(&["timeline", "document"]);
    assert_eq!(partial["words"][0]["text"], "乙");
    let remaining = partial["editTraces"].as_array().unwrap();
    assert_eq!(remaining.len(), 2);
    for cut in remaining {
        edit(serde_json::json!({"op":"restore_delete","deleteId":cut["deleteId"]}));
    }
    assert_eq!(
        run(&["document", "read"])["paragraphs"][0]["text"],
        "甲乙丙"
    );
}

#[test]
fn document_correct_replaces_contiguous_units_and_only_queues_local_alignment() {
    let fixture = tempfile::tempdir().unwrap();
    let project = fixture.path().join("correction.podedit");
    let audio = fixture.path().join("original.mkv");
    let input = fixture.path().join("input.json");
    mix_fixture(&audio);
    let project = project.to_str().unwrap();
    let run = |args: &[&str]| {
        let mut command = vec!["--project", project];
        command.extend_from_slice(args);
        cli(&command)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", audio.to_str().unwrap()])["ok"],
        true
    );
    std::fs::write(&input, r#"{"words":[{"id":"first","text":"山","startUs":10000,"endUs":100000,"characterTimed":true},{"id":"second","text":"冬","startUs":100000,"endUs":180000,"characterTimed":true}]}"#).unwrap();
    assert_eq!(
        run(&[
            "track",
            "put-document",
            "--asset",
            "asset-1",
            "--stream",
            "0",
            "--input",
            input.to_str().unwrap()
        ])["ok"],
        true
    );
    let before = run(&["timeline", "document"]);
    std::fs::write(
        &input,
        serde_json::json!({"baseRevision":before["result"]["revision"],"baseChange":before["result"]["change"],
            "at":{"paragraph":"P1","quote":"山冬"},"text":"山东"}).to_string(),
    )
    .unwrap();
    let result = run(&["document", "correct", "--input", input.to_str().unwrap()]);
    assert_eq!(result["ok"], true, "{result}");
    let after = run(&["timeline", "document"]);
    assert_eq!(
        after["result"]["audioRevision"],
        before["result"]["audioRevision"]
    );
    assert_eq!(after["result"]["words"][0]["text"], "山东");
    assert_ne!(after["result"]["words"][0]["characterTimed"], true);
    let jobs = run(&["speech", "status"]);
    assert_eq!(jobs["result"][0]["alignment"]["queued"], 1);
    assert_eq!(jobs["result"][0]["transcription"]["queued"], 0);
}
