#[test]
fn cli_probes_all_tracks_and_registers_sources_without_resetting_project() {
    let location = tempfile::tempdir().unwrap();
    let mkv = location.path().join("下集.mkv");
    mix_fixture(&mkv);
    let mkv = mkv.to_str().unwrap();
    let probe = cli(&["media", "probe", "--input", mkv]);
    assert_eq!(probe["ok"], true, "{probe}");
    assert_eq!(probe["result"]["primaryStreamIndex"], 0);
    let tracks = probe["result"]["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 3);
    assert_eq!(tracks[1]["title"], "主持人");
    assert_eq!(tracks[1]["startUs"], 100_000);

    let path = location.path().join("project.sqlite");
    let project = path.to_str().unwrap();
    assert_eq!(
        cli(&["--project", project, "project", "create"])["ok"],
        true
    );
    let added = cli(&["--project", project, "asset", "add", "--input", mkv]);
    assert_eq!(added["ok"], true, "{added}");
    assert_eq!(added["result"]["alignmentStatus"], "pending");
    let retry = cli(&["--project", project, "asset", "add", "--input", mkv]);
    assert_eq!(retry["result"]["id"], added["result"]["id"]);

    let wav = location.path().join("上集.wav");
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=0.2"])
        .arg(&wav)
        .output()
        .unwrap();
    assert!(output.status.success());
    let second = cli(&[
        "--project",
        project,
        "asset",
        "add",
        "--input",
        wav.to_str().unwrap(),
    ]);
    assert_eq!(second["ok"], true, "{second}");
    assert_ne!(second["result"]["id"], added["result"]["id"]);
    let assets = cli(&["--project", project, "asset", "list"]);
    assert_eq!(assets["result"]["assets"].as_array().unwrap().len(), 2);
    assert_eq!(
        assets["result"]["assets"][0]["media"]["tracks"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        assets["result"]["assets"][1]["media"]["tracks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn existing_asset_can_change_primary_by_stream_index_without_losing_tracks() {
    let location = tempfile::tempdir().unwrap();
    let mkv = location.path().join("tracks.mkv");
    mix_fixture(&mkv);
    let path = location.path().join("project.sqlite");
    let project = path.to_str().unwrap();
    let cli_at = |args: &[&str]| {
        let mut full = vec!["--project", project];
        full.extend(args);
        cli(&full)
    };
    assert_eq!(cli_at(&["project", "create"])["ok"], true);
    let added = cli_at(&[
        "asset",
        "add",
        "--input",
        mkv.to_str().unwrap(),
        "--primary-stream",
        "1",
    ]);
    assert_eq!(added["result"]["media"]["primaryStreamIndex"], 1);
    let id = added["result"]["id"].as_str().unwrap();
    let invalid = cli_at(&[
        "asset",
        "set-primary",
        "--asset",
        id,
        "--primary-stream",
        "9",
    ]);
    assert_eq!(invalid["error"]["code"], "UNKNOWN_AUDIO_TRACK", "{invalid}");
    let next = cli_at(&[
        "asset",
        "set-primary",
        "--asset",
        id,
        "--primary-stream",
        "2",
    ]);
    assert_eq!(next["result"]["media"]["primaryStreamIndex"], 2, "{next}");
    let after = cli_at(&["asset", "list"]);
    assert_eq!(
        after["result"]["assets"][0]["media"]["tracks"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        after["result"]["assets"][0]["media"]["primaryStreamIndex"],
        2
    );
}

#[test]
fn cli_round_trips_aligned_words_marks_and_outline_by_track() {
    let location = tempfile::tempdir().unwrap();
    let mkv = location.path().join("tracks.mkv");
    mix_fixture(&mkv);
    let path = location.path().join("project.sqlite");
    let project = path.to_str().unwrap();
    let cli_at = |args: &[&str]| {
        let mut full = vec!["--project", project];
        full.extend(args);
        cli(&full)
    };
    assert_eq!(cli_at(&["project", "create"])["ok"], true);
    let added = cli_at(&["asset", "add", "--input", mkv.to_str().unwrap()]);
    let id = added["result"]["id"].as_str().unwrap();
    let document = serde_json::json!({
        "words": [
            {"id":"w1","text":"好","startUs":100_000,"endUs":150_000},
            {"id":"w2","text":"啊","startUs":150_000,"endUs":210_000}
        ],
        "marks": [{"id":"m1","type":"filler","origin":"user","anchor":{"scope":"source","ids":["w2"]},"note":"句尾"}],
        "outline": [{"id":"o1","label":"开场","firstWordId":"w1","lastWordId":"w2"}]
    });
    let doc_path = location.path().join("words.json");
    std::fs::write(&doc_path, document.to_string()).unwrap();
    let doc_path = doc_path.to_str().unwrap();
    let stored = cli_at(&[
        "track",
        "put-document",
        "--asset",
        id,
        "--stream",
        "1",
        "--input",
        doc_path,
    ]);
    assert_eq!(stored["ok"], true, "{stored}");
    assert_eq!(stored["result"]["alignmentStatus"], "partial");
    let read = cli_at(&["track", "read-document", "--asset", id, "--stream", "1"]);
    assert_eq!(read["result"]["document"], document, "{read}");
    let missing = cli_at(&["track", "read-document", "--asset", id, "--stream", "0"]);
    assert_eq!(missing["error"]["code"], "ALIGNMENT_NOT_READY");
    let list = cli_at(&["asset", "list"]);
    assert!(list["result"]["assets"][0].get("documents").is_none());
    let mut invalid = document.clone();
    invalid["outline"][0]["lastWordId"] = "foreign".into();
    std::fs::write(doc_path, invalid.to_string()).unwrap();
    let rejected = cli_at(&[
        "track",
        "put-document",
        "--asset",
        id,
        "--stream",
        "1",
        "--input",
        doc_path,
    ]);
    assert_eq!(rejected["error"]["code"], "INVALID_TRACK_DOCUMENT");
    let preserved = cli_at(&["track", "read-document", "--asset", id, "--stream", "1"]);
    assert_eq!(preserved["result"]["document"], document);
    let snapshot = cli_at(&["project", "status"]);
    std::fs::write(
        doc_path,
        serde_json::json!([{"id":"speaker","sourceId":id,"stream":1,
            "sourceStartFrame":4800,"sourceEndFrame":10080}])
        .to_string(),
    )
    .unwrap();
    let timeline = cli_at(&[
        "timeline",
        "compose",
        "--base-revision",
        &snapshot["result"]["revision"].to_string(),
        "--input",
        doc_path,
    ]);
    assert_eq!(timeline["ok"], true, "{timeline}");
    let projection = cli_at(&["timeline", "document"]);
    assert_eq!(
        projection["result"]["words"][0]["heading"],
        serde_json::json!({"level":1,"title":"开场"})
    );
    assert_eq!(projection["result"]["marks"][0]["note"], "句尾");
}

#[test]
fn imported_track_can_be_paged_and_marked_without_changing_the_audio_revision() {
    let location = tempfile::tempdir().unwrap();
    let mkv = location.path().join("tracks.mkv");
    mix_fixture(&mkv);
    let project = location.path().join("project.sqlite");
    let cli_at = |args: &[&str]| {
        let mut full = vec!["--project", project.to_str().unwrap()];
        full.extend(args);
        cli(&full)
    };
    cli_at(&["project", "create"]);
    let added = cli_at(&["asset", "add", "--input", mkv.to_str().unwrap()]);
    let asset = added["result"]["id"].as_str().unwrap();
    let input = location.path().join("input.json");
    let document = serde_json::json!({"words":[
        {"id":"cue-1","text":"你好","startUs":0,"endUs":100_000},
        {"id":"cue-2","text":"嗯然后","startUs":100_000,"endUs":200_000}
    ]});
    std::fs::write(&input, document.to_string()).unwrap();
    let input = input.to_str().unwrap();
    assert_eq!(
        cli_at(&[
            "track",
            "put-document",
            "--asset",
            asset,
            "--stream",
            "0",
            "--input",
            input
        ])["ok"],
        true
    );
    let page = cli_at(&[
        "track",
        "read-page",
        "--asset",
        asset,
        "--stream",
        "0",
        "--max-chars",
        "4",
    ]);
    assert_eq!(
        page["result"]["words"],
        serde_json::json!([document["words"][0]]),
        "{page}"
    );
    assert_eq!(page["result"]["nextOffset"], 1);
    let revision = page["result"]["revision"].to_string();
    let mark = serde_json::json!({"type":"filler","origin":"user","anchor":{"scope":"source","ids":["cue-2"]}});
    std::fs::write(input, mark.to_string()).unwrap();
    let add_mark = || {
        cli_at(&[
            "track",
            "add-mark",
            "--asset",
            asset,
            "--stream",
            "0",
            "--base-revision",
            &revision,
            "--input",
            input,
        ])
    };
    assert_eq!(
        add_mark()["result"]["marks"][0]["anchor"]["ids"][0],
        "cue-2"
    );
    let second = cli_at(&[
        "track",
        "read-page",
        "--asset",
        asset,
        "--stream",
        "0",
        "--max-chars",
        "4",
        "--offset",
        "1",
        "--base-revision",
        &revision,
    ]);
    assert_eq!(second["result"]["words"][0], document["words"][1]);
    assert_eq!(second["result"]["marks"][0]["type"], "filler");
    let mut invalid = mark;
    invalid["type"] = "needs_review".into();
    std::fs::write(input, invalid.to_string()).unwrap();
    assert_eq!(add_mark()["error"]["code"], "INVALID_MARK");

    let heading = serde_json::json!({"wordId":"cue-1","kind":"heading","level":1,"title":"开场"});
    std::fs::write(input, heading.to_string()).unwrap();
    let structured = cli_at(&[
        "track",
        "set-structure",
        "--asset",
        asset,
        "--stream",
        "0",
        "--base-revision",
        &revision,
        "--input",
        input,
    ]);
    assert_eq!(
        structured["result"]["structure"],
        serde_json::json!([heading]),
        "{structured}"
    );
    let current = cli_at(&["project", "status"])["result"]["revision"].to_string();
    let invalid = serde_json::json!({"wordId":"cue-2","kind":"heading","level":3,"title":"跳级"});
    std::fs::write(input, invalid.to_string()).unwrap();
    assert_eq!(
        cli_at(&[
            "track",
            "set-structure",
            "--asset",
            asset,
            "--stream",
            "0",
            "--base-revision",
            &current,
            "--input",
            input
        ])["error"]["code"],
        "INVALID_STRUCTURE"
    );
    assert_eq!(
        cli_at(&["edit", "undo", "--base-revision", &current])["ok"],
        true
    );
    let restored = cli_at(&["track", "read-document", "--asset", asset, "--stream", "0"]);
    assert!(restored["result"]["document"].get("structure").is_none());
    assert_eq!(restored["result"]["document"]["marks"][0]["type"], "filler");
}

#[test]
fn project_import_keeps_track_documents_and_remaps_asset_ids() {
    let directory = tempfile::tempdir().unwrap();
    let media = directory.path().join("tracks.mkv");
    mix_fixture(&media);
    let media = media.to_str().unwrap();
    let source = directory.path().join("source.sqlite");
    let target = directory.path().join("target.sqlite");
    let source = source.to_str().unwrap();
    let target = target.to_str().unwrap();
    for project in [source, target] {
        assert_eq!(
            cli(&["--project", project, "project", "create"])["ok"],
            true
        );
        let asset = cli(&["--project", project, "asset", "add", "--input", media]);
        assert_eq!(asset["result"]["id"], "asset-1");
    }
    let doc = directory.path().join("doc.json");
    std::fs::write(&doc, r#"{"words":[{"id":"w1","text":"开场","startUs":110000,"endUs":200000}],"outline":[{"id":"o1","label":"开场","firstWordId":"w1","lastWordId":"w1"}]}"#).unwrap();
    let stored = cli(&[
        "--project",
        source,
        "track",
        "put-document",
        "--asset",
        "asset-1",
        "--stream",
        "1",
        "--input",
        doc.to_str().unwrap(),
    ]);
    assert_eq!(stored["ok"], true, "{stored}");
    let imported = cli(&["--project", target, "project", "import", "--input", source]);
    assert_eq!(
        imported["result"]["assetIds"]["asset-1"], "asset-2",
        "{imported}"
    );
    let check = cli(&[
        "--project",
        target,
        "track",
        "read-document",
        "--asset",
        "asset-2",
        "--stream",
        "1",
    ]);
    assert_eq!(check["result"]["document"]["words"][0]["startUs"], 110000);
    assert_eq!(check["result"]["document"]["outline"][0]["label"], "开场");
    let retry = cli(&["--project", target, "project", "import", "--input", source]);
    assert_eq!(retry["result"], imported["result"]);
    let same = cli(&["--project", target, "project", "import", "--input", target]);
    assert_eq!(same["error"]["code"], "SAME_PROJECT");
    let list = cli(&["--project", target, "asset", "list"]);
    assert_eq!(list["result"]["assets"].as_array().unwrap().len(), 2);
    assert_eq!(list["result"]["assets"][0]["alignmentStatus"], "pending");
    assert_eq!(list["result"]["assets"][1]["alignmentStatus"], "partial");
}

#[test]
fn imports_subtitles_after_insert_and_distinguishes_group_and_single_stream() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("three.mkv");
    mix_fixture(&source);
    let db = dir.path().join("project.sqlite");
    let input = dir.path().join("operation.json");
    let srt = dir.path().join("source.srt");
    let file = input.to_str().unwrap();
    let subtitle = srt.to_str().unwrap();
    let run = |args: &[&str]| {
        let mut all = vec!["--project", db.to_str().unwrap()];
        all.extend(args);
        cli(&all)
    };
    let document = || run(&["timeline", "document"])["result"].clone();
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", source.to_str().unwrap()])["ok"],
        true
    );
    std::fs::write(
        &input,
        r#"{"op":"insert_asset","assetId":"asset-1","stream":1,"atFrame":19200}"#,
    )
    .unwrap();
    let before = document();
    let inserted = run(&[
        "timeline",
        "edit",
        "--base-revision",
        &before["revision"].to_string(),
        "--input",
        file,
    ]);
    assert_eq!(inserted["ok"], true, "{inserted}");
    assert_eq!(inserted["result"]["clips"][1]["stream"], 1);
    assert!(inserted["result"]["clips"][0]["stream"].is_null());
    let reloaded = document();
    assert_eq!(reloaded["words"].as_array().unwrap().len(), 0);
    std::fs::write(
        &srt,
        "\u{feff}1\r\n00:00:00,010 --> 00:00:00,050\r\n只属于嘉宾\r\n",
    )
    .unwrap();
    let import = || {
        run(&[
            "track",
            "import-srt",
            "--asset",
            "asset-1",
            "--stream",
            "1",
            "--input",
            subtitle,
        ])
    };
    let imported = import();
    assert_eq!(imported["ok"], true, "{imported}");
    assert_eq!(imported["result"]["alignedStreams"], serde_json::json!([1]));
    let after = document();
    assert_eq!(after["timeline"]["clips"], reloaded["timeline"]["clips"]);
    assert_eq!(after["words"][0]["text"], "只属于嘉宾");
    assert_eq!(after["words"][0]["startFrame"], 24480);
    assert_eq!(import()["ok"], true);
    assert_eq!(document()["revision"], after["revision"]);
    std::fs::write(&srt, "1\n00:00:00,010 --> 00:00:00,050\n另一个版本\n").unwrap();
    assert_eq!(import()["error"]["code"], "SUBTITLES_ALREADY_ATTACHED");
    assert_eq!(document(), after);
    std::fs::write(
        &input,
        r#"{"op":"insert_asset","assetId":"asset-1","stream":99,"atFrame":0}"#,
    )
    .unwrap();
    assert_eq!(
        run(&[
            "timeline",
            "edit",
            "--base-revision",
            &after["revision"].to_string(),
            "--input",
            file
        ])["error"]["code"],
        "UNKNOWN_AUDIO_TRACK"
    );
}

#[test]
fn multitrack_subtitles_edit_preview_export_and_undo_round_trip() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let source = root.join("source.mkv");
    mix_fixture(&source);
    let db = root.join("project.sqlite");
    let srt = root.join("source.srt");
    std::fs::write(
        &srt,
        "1\n00:00:00,000 --> 00:00:00,040\n开头\n\n2\n00:00:00,040 --> 00:00:00,080\n删去这一句\n\n3\n00:00:00,080 --> 00:00:00,120\n结尾\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let mut command = vec!["--project", db.to_str().unwrap()];
        command.extend(args);
        let response = cli(&command);
        assert_eq!(response["ok"], true, "{response}");
        response["result"].clone()
    };
    run(&["project", "create"]);
    let asset = run(&["asset", "add", "--input", source.to_str().unwrap()]);
    assert_eq!(asset["media"]["tracks"].as_array().unwrap().len(), 3);
    run(&[
        "track",
        "import-srt",
        "--asset",
        asset["id"].as_str().unwrap(),
        "--stream",
        "0",
        "--input",
        srt.to_str().unwrap(),
    ]);

    let timeline = || run(&["timeline", "document"]);
    let manuscript = || {
        run(&["document", "read", "--max-chars", "200"])["paragraphs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["text"].as_str().unwrap())
            .collect::<String>()
    };
    let export = |view: &Value, filename: &str| {
        let output = root.join(filename);
        run(&[
            "timeline",
            "export",
            "--base-revision",
            &view["revision"].to_string(),
            "--output",
            output.to_str().unwrap(),
        ]);
        read_stereo_frames(&output)
    };

    let initial = timeline();
    assert_eq!(manuscript(), "开头删去这一句结尾");
    let before = export(&initial, "before.wav");
    let word = &initial["words"][1];
    let edit = root.join("cut.json");
    std::fs::write(
        &edit,
        serde_json::json!({"op":"delete_ranges",
        "ranges":[{"start":word["startFrame"], "end":word["endFrame"]}]})
        .to_string(),
    )
    .unwrap();
    run(&[
        "timeline",
        "edit",
        "--base-revision",
        &initial["revision"].to_string(),
        "--input",
        edit.to_str().unwrap(),
    ]);

    let edited = timeline();
    assert_eq!(manuscript(), "开头结尾");
    assert_eq!(
        edited["words"][1]["cutBefore"],
        serde_json::json!({"frame":1920, "skippedFrames":1920})
    );
    assert_eq!(
        edited["editTraces"],
        serde_json::json!([{"kind":"delete", "frame":1920, "text":"删去这一句","deleteId":"delete-1-0","canRestore":true}])
    );
    let after = export(&edited, "after.wav");
    assert_eq!(before.len() - after.len(), 1920);
    let preview = root.join("preview.wav");
    run(&[
        "timeline",
        "preview",
        "--base-revision",
        &edited["revision"].to_string(),
        "--start-us",
        "20000",
        "--end-us",
        "60000",
        "--output",
        preview.to_str().unwrap(),
    ]);
    assert_eq!(read_stereo_frames(&preview), after[960..2880]);

    run(&[
        "edit",
        "undo",
        "--base-revision",
        &edited["revision"].to_string(),
    ]);
    let restored = timeline();
    assert_eq!(restored["words"], initial["words"]);
    assert_eq!(manuscript(), "开头删去这一句结尾");
    assert_eq!(export(&restored, "restored.wav"), before);
}

#[test]
fn project_document_backup_cache_and_portable_media() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let source = root.join("fixture.mkv");
    mix_fixture(&source);
    let original = root.join("legacy.sqlite");
    let inputs = root.join("inputs.json");
    let subtitle = root.join("fixture.srt");
    std::fs::write(&subtitle, "1\n00:00:00,030 --> 00:00:00,200\n合成测试\n").unwrap();
    std::fs::write(
        &inputs,
        serde_json::json!([{ "input": source, "subtitle": subtitle }]).to_string(),
    )
    .unwrap();
    let run = |project: &std::path::Path, args: &[&str]| {
        let mut parameters = vec!["--project", project.to_str().unwrap()];
        parameters.extend(args);
        let response = cli(&parameters);
        assert_eq!(response["ok"], true, "{response}");
        response["result"].clone()
    };
    run(&original, &["project", "create"]);
    run(
        &original,
        &[
            "project",
            "ingest",
            "--input",
            inputs.to_str().unwrap(),
            "--apply",
        ],
    );
    run(&original, &["project", "rename", "--text", "测试工程"]);
    let project = root.join("fixture.podedit");
    run(
        &original,
        &["project", "save-as", "--output", project.to_str().unwrap()],
    );
    let document = run(&project, &["timeline", "document"]);
    assert_eq!(document["words"][0]["text"], "合成测试");
    let cache = run(&project, &["project", "files"]);
    assert_eq!(cache["cacheBytes"], 0);
    assert_eq!(cache["title"], "测试工程");
    let directory = std::path::Path::new(cache["cachePath"].as_str().unwrap());
    std::fs::create_dir(directory).unwrap();
    std::fs::write(directory.join("decode-fixture"), [0; 32]).unwrap();
    std::fs::write(directory.join("unrelated"), [0; 64]).unwrap();
    assert_eq!(run(&project, &["project", "files"])["cacheBytes"], 32);
    run(&project, &["wave", "clear-cache"]);
    assert!(directory.join("unrelated").is_file());
    assert_eq!(run(&project, &["project", "files"])["cacheBytes"], 0);
    assert_eq!(
        run(&project, &["timeline", "document"])["revision"],
        document["revision"]
    );
    let output = root.join("package");
    let packed = run(
        &project,
        &["project", "package", "--output", output.to_str().unwrap()],
    );
    let packed = std::path::Path::new(packed["path"].as_str().unwrap());
    assert_eq!(
        run(packed, &["timeline", "document"])["words"][0]["text"],
        "合成测试"
    );
    assert!(output.join("素材").join("fixture.mkv").is_file());
    let moved = root.join("moved");
    std::fs::rename(&output, &moved).unwrap();
    let relocated = moved.join(packed.file_name().unwrap());
    assert_eq!(
        run(&relocated, &["project", "files"])["missingMedia"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        run(
            &relocated,
            &[
                "project",
                "relink",
                "--input",
                moved.join("素材").to_str().unwrap()
            ]
        )["relinked"],
        1
    );
    assert!(source.is_file());
    run(&project, &["project", "delete-file", "--apply"]);
    assert!(!project.exists());
    assert!(source.is_file());
    assert!(original.is_file());
}

#[test]
fn cli_reads_latest_while_renderer_stays_at_old_watermark() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("test.podedit");
    let project = path.to_str().unwrap();
    let input = root.path().join("doc.json");
    let output = root.path().join("excerpt.wav");
    let source = root.path().join("source.mkv");
    mix_fixture(&source);
    let run = |args: &[&str]| {
        let response = cli(&[&["--project", project][..], args].concat());
        assert_eq!(response["ok"], true, "{response}");
        response["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", source.to_str().unwrap()]);
    let put = |stream: &str, text: &str| {
        std::fs::write(&input,serde_json::json!({"words":[{"id":"first","text":"前","startUs":110000,"endUs":125000,"characterTimed":true},
            {"id":"tail","text":text,"startUs":140000,"endUs":170000,"characterTimed":true}]}).to_string()).unwrap();
        cli(&[
            "--project",
            project,
            "track",
            "put-document",
            "--asset",
            "asset-1",
            "--stream",
            stream,
            "--input",
            input.to_str().unwrap(),
        ])
    };
    for stream in ["0", "1"] {
        assert_eq!(put(stream, "甲")["ok"], true);
    }
    let before = run(&["timeline", "document"]);
    let after = before["change"].to_string();
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER refuse BEFORE UPDATE OF state ON project BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    assert_eq!(put("0", "旧")["ok"], false);
    assert_eq!(run(&["timeline", "document"]), before);
    db.execute_batch("DROP TRIGGER refuse;").unwrap();
    assert_eq!(put("0", "乙")["ok"], true);
    assert_eq!(put("1", "丙")["ok"], true);
    // No renderer read since 'before'. Each CLI below opens its own connection.
    let found = run(&["document", "find", "--text", "乙"]);
    assert_eq!(found["matches"].as_array().unwrap().len(), 1);
    for (stream, expected) in [("0", "乙"), ("1", "丙")] {
        let doc = run(&[
            "track",
            "read-document",
            "--asset",
            "asset-1",
            "--stream",
            stream,
        ]);
        assert_eq!(doc["document"]["words"][1]["text"], expected);
        assert_eq!(doc["document"]["words"][1]["startUs"], 140000);
    }
    let latest = run(&["timeline", "document"]);
    assert_eq!(latest["change"], found["change"]);
    assert_eq!(latest["words"][1]["text"], "乙");
    let selection = |doc: &Value| {
        std::fs::write(&input,serde_json::json!({"baseRevision":doc["revision"],"baseChange":doc["change"],"at":{"quote":"乙"}}).to_string()).unwrap();
        cli(&[
            "--project",
            project,
            "document",
            "export",
            "--input",
            input.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ])
    };
    assert_eq!(selection(&before)["error"]["code"], "VERSION_CONFLICT");
    let mut stale = latest.clone();
    stale["change"] = before["change"].clone();
    assert_eq!(selection(&stale)["error"]["code"], "STALE_TEXT_RANGE");
    let exported = selection(&latest);
    assert_eq!(exported["result"]["sampleCount"], 1440, "{exported}");
    assert!(output.metadata().unwrap().len() > 44);
    let feed = run(&["timeline", "changes", "--after", &after]);
    assert_eq!(feed["reset"], false);
    assert_eq!(feed["changes"].as_array().unwrap().len(), 2);
    assert_eq!(feed["changes"][0]["words"][0], latest["words"][1]);
    assert_eq!(feed["changes"][1]["speech"]["stream"], 1);
    assert_eq!(feed["changes"][1]["words"], serde_json::json!([]));
    db.execute(
        "DELETE FROM manuscript_changes WHERE change_no=?1",
        [latest["change"].as_i64().unwrap() - 1],
    )
    .unwrap();
    assert_eq!(
        run(&["timeline", "changes", "--after", &after])["reset"],
        true
    );
}
