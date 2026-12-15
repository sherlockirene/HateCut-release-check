#[test]
fn timeline_places_repeated_sources_at_distinct_positions_and_renders_multiple_assets() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("project.sqlite");
    let source_a = dir.path().join("a.mkv");
    let source_b = dir.path().join("b.mkv");
    mix_fixture(&source_a);
    mix_fixture(&source_b);
    let run = |args: &[&str]| {
        let mut values = vec!["--project", db.to_str().unwrap()];
        values.extend_from_slice(args);
        cli(&values)
    };
    let ok = |args: &[&str]| {
        let result = run(args);
        assert_eq!(result["ok"], true, "{result}");
        result["result"].clone()
    };
    ok(&["project", "create"]);
    ok(&["asset", "add", "--input", source_a.to_str().unwrap()]);
    ok(&[
        "asset",
        "add",
        "--input",
        source_b.to_str().unwrap(),
        "--primary-stream",
        "2",
    ]);
    let doc = dir.path().join("document.json");
    std::fs::write(
        &doc,
        r#"{"words":[{"id":"hello","text":"好","startUs":20000,"endUs":40000}]}"#,
    )
    .unwrap();
    ok(&[
        "track",
        "put-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--input",
        doc.to_str().unwrap(),
    ]);
    let base = ok(&["project", "status"])["revision"].to_string();
    let input = dir.path().join("timeline.json");
    std::fs::write(
        &input,
        r#"[
      {"id":"a-first","sourceId":"asset-1","sourceStartFrame":0,"sourceEndFrame":4800},
      {"id":"b-second","sourceId":"asset-2","sourceStartFrame":0,"sourceEndFrame":4800},
      {"id":"a-repeat","sourceId":"asset-1","sourceStartFrame":0,"sourceEndFrame":4800}
    ]"#,
    )
    .unwrap();
    let composed = ok(&[
        "timeline",
        "compose",
        "--base-revision",
        &base,
        "--input",
        input.to_str().unwrap(),
    ]);
    assert_eq!(composed["sampleCount"], 14400);
    assert_eq!(composed["clips"][2]["timelineStartFrame"], 9600);
    assert_eq!(composed["syncGroups"][0]["tracks"][1]["offsetFrames"], 4800);
    let revision = composed["revision"].to_string();
    let places = ok(&[
        "timeline", "locate", "--asset", "asset-1", "--stream", "0", "--word", "hello",
    ]);
    assert_eq!(
        places["positions"],
        serde_json::json!([
            {"clipId":"a-first","startFrame":960,"endFrame":1920},
            {"clipId":"a-repeat","startFrame":10560,"endFrame":11520}
        ])
    );
    let export = dir.path().join("full.wav");
    let audition = dir.path().join("audition.wav");
    ok(&[
        "timeline",
        "export",
        "--base-revision",
        &revision,
        "--output",
        export.to_str().unwrap(),
    ]);
    ok(&[
        "timeline",
        "preview",
        "--base-revision",
        &revision,
        "--start-us",
        "90000",
        "--end-us",
        "210000",
        "--output",
        audition.to_str().unwrap(),
    ]);
    let frames = read_stereo_frames(&export);
    assert_eq!(&frames[..4800], &frames[9600..]);
    assert_ne!(&frames[..4800], &frames[4800..9600]);
    assert_eq!(read_stereo_frames(&audition), &frames[4320..10080]);
    assert_eq!(ok(&["timeline", "read"]), composed);
    assert_eq!(
        run(&[
            "timeline",
            "compose",
            "--base-revision",
            &base,
            "--input",
            input.to_str().unwrap()
        ])["error"]["code"],
        "VERSION_CONFLICT"
    );
    let undone = ok(&["edit", "undo", "--base-revision", &revision]);
    assert_eq!(ok(&["timeline", "read"])["sampleCount"], 19200);
    ok(&[
        "edit",
        "redo",
        "--base-revision",
        &undone["revision"].to_string(),
    ]);
    assert_eq!(ok(&["timeline", "read"])["clips"], composed["clips"]);
}

#[test]
fn main_sequence_edits_ranges_from_one_revision_and_preserves_occurrences() {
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
    let original = words();
    assert_eq!(original["result"]["sequenceId"], "main", "{original}");
    assert_eq!(original["result"]["words"][1]["clipId"], "repeat");
    let edit = |revision| {
        run(&[
            "timeline",
            "edit",
            "--base-revision",
            revision,
            "--input",
            input,
        ])
    };
    std::fs::write(
        input,
        r#"{"op":"move_clip","clipId":"repeat","beforeId":"first"}"#,
    )
    .unwrap();
    assert_eq!(edit("2")["result"]["clips"][0]["id"], "repeat");
    assert_eq!(words()["result"]["words"][0]["clipId"], "repeat");
    std::fs::write(input, r#"{"op":"delete_ranges","ranges":[{"start":5000,"end":5500},{"start":5300,"end":5700},{"start":5800,"end":6000}]}"#).unwrap();
    assert_eq!(edit("2")["error"]["code"], "VERSION_CONFLICT");
    let deleted = edit("3");
    assert_eq!(deleted["result"]["sampleCount"], 13500, "{deleted}");
    assert_eq!(deleted["result"]["clips"][0]["sourceEndFrame"], 4800);
    assert_eq!(deleted["result"]["clips"][1]["id"], "first");
    assert!(
        words()["result"]["words"]
            .as_array()
            .unwrap()
            .iter()
            .any(|word| word["cutBefore"]["skippedFrames"] == 700)
    );
    assert_eq!(
        deleted["result"]["clips"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["id"],
        "mono"
    );
    std::fs::write(
        input,
        r#"{"op":"delete_ranges","ranges":[{"start":0,"end":100},{"start":100,"end":900000}]}"#,
    )
    .unwrap();
    assert_eq!(edit("4")["error"]["code"], "INVALID_TIMELINE");
    assert_eq!(run(&["timeline", "read"])["result"]["sampleCount"], 13500);
    assert_eq!(run(&["edit", "undo", "--base-revision", "4"])["ok"], true);
    assert_eq!(words()["result"]["words"][0]["clipId"], "repeat");
    assert_eq!(run(&["timeline", "read"])["result"]["sampleCount"], 14400);
    std::fs::write(input, r#"{"op":"add_mark","targets":[{"clipId":"repeat","wordId":"w1"}],"kind":"quote","origin":"user"}"#).unwrap();
    assert_eq!(edit("4")["ok"], true, "独立源标记可在无关版本更新后保存");
    let doc = words();
    assert_eq!(
        doc["result"]["marks"][0]["anchor"]["ids"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    std::fs::write(input, r#"{"op":"set_structure","target":{"clipId":"first","wordId":"w1"},"structure":{"kind":"heading","level":1,"title":"第二次出现"}}"#).unwrap();
    assert_eq!(edit("5")["ok"], true);
    let doc = words();
    assert!(doc["result"]["words"][0]["heading"].is_null());
    assert_eq!(doc["result"]["words"][1]["heading"]["title"], "第二次出现");
    std::fs::write(
        input,
        r#"{"op":"move_range","start":4800,"end":9600,"before":0}"#,
    )
    .unwrap();
    let moved = edit("6");
    assert_eq!(moved["result"]["clips"][0]["id"], "first", "{moved}");
    assert_eq!(moved["result"]["sampleCount"], 14400);
    assert_eq!(
        words()["result"]["words"][0]["heading"]["title"],
        "第二次出现"
    );
    std::fs::write(input, r#"{"op":"set_structure","target":{"clipId":"repeat","wordId":"w1"},"structure":{"kind":"paragraph"}}"#).unwrap();
    assert_eq!(edit("7")["ok"], true);
    assert_eq!(words()["result"]["words"][1]["paragraphStart"], true);
}

#[test]
fn insert_asset_splits_once_and_ripples_cues_and_audio_in_a_single_undoable_edit() {
    let dir = tempfile::tempdir().unwrap();
    let lower = dir.path().join("lower.mkv");
    mix_fixture(&lower);
    let upper = dir.path().join("upper.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=f=721:r=48000:d=0.25"
            ])
            .arg(&upper)
            .status()
            .unwrap()
            .success()
    );
    let db = dir.path().join("project.sqlite");
    let input = dir.path().join("edit.json");
    let run = |args: &[&str]| {
        let mut all = vec!["--project", db.to_str().unwrap()];
        all.extend(args);
        cli(&all)
    };
    let file = input.to_str().unwrap();
    let write = |data: Value| std::fs::write(&input, data.to_string()).unwrap();
    assert_eq!(run(&["project", "create"])["ok"], true);
    for (asset, path, words) in [
        (
            "asset-1",
            &lower,
            serde_json::json!([
                {"id":"start","text":"下集开头","startUs":0,"endUs":100000},
                {"id":"end","text":"下集后半","startUs":240000,"endUs":300000}
            ]),
        ),
        (
            "asset-2",
            &upper,
            serde_json::json!([
                {"id":"insert","text":"上集插段","startUs":25000,"endUs":175000}
            ]),
        ),
    ] {
        assert_eq!(
            run(&["asset", "add", "--input", path.to_str().unwrap()])["ok"],
            true
        );
        write(serde_json::json!({"words":words}));
        assert_eq!(
            run(&[
                "track",
                "put-document",
                "--asset",
                asset,
                "--stream",
                "0",
                "--input",
                file
            ])["ok"],
            true
        );
    }
    let before = run(&["timeline", "document"])["result"].clone();
    let revision = before["revision"].to_string();
    write(serde_json::json!({"op":"insert_asset","assetId":"asset-2","atFrame":19201}));
    assert_eq!(
        run(&[
            "timeline",
            "edit",
            "--base-revision",
            &revision,
            "--input",
            file
        ])["error"]["code"],
        "INVALID_TIMELINE"
    );
    assert_eq!(run(&["timeline", "document"])["result"], before);
    write(serde_json::json!({"op":"insert_asset","assetId":"asset-2","atFrame":9600}));
    let res = run(&[
        "timeline",
        "edit",
        "--base-revision",
        &revision,
        "--input",
        file,
    ]);
    assert_eq!(res["ok"], true, "{res}");
    let inserted = run(&["timeline", "document"])["result"].clone();
    assert_eq!(inserted["timeline"]["sampleCount"], 31200);
    assert_eq!(inserted["timeline"]["clips"][1]["sourceId"], "asset-2");
    assert_eq!(inserted["timeline"]["clips"][1]["timelineStartFrame"], 9600);
    assert_eq!(
        inserted["timeline"]["syncGroups"][0]["tracks"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(inserted["words"][0]["text"], "下集开头");
    assert_eq!(inserted["words"][1]["text"], "上集插段");
    assert_eq!(inserted["words"][1]["startFrame"], 10800);
    assert_eq!(inserted["words"][2]["text"], "下集后半");
    assert_eq!(inserted["words"][2]["startFrame"], 23520);
    let rev = inserted["revision"].to_string();
    let out = dir.path().join("edited.wav");
    let audio = run(&[
        "timeline",
        "export",
        "--base-revision",
        &rev,
        "--output",
        out.to_str().unwrap(),
    ]);
    assert_eq!(audio["result"]["sampleCount"], 31200);
    let cached = run(&["timeline", "cache-read", "--base-revision", &rev]);
    assert_eq!(
        cached["result"]["ready"],
        serde_json::json!([{"start":0,"end":31200}])
    );

    assert_eq!(
        run(&[
            "timeline",
            "edit",
            "--base-revision",
            &revision,
            "--input",
            file
        ])["error"]["code"],
        "VERSION_CONFLICT"
    );
    // A rejected stale edit must not write a new revision or alter visible content.
    assert_eq!(run(&["timeline", "document"])["result"], inserted);
    assert_eq!(run(&["edit", "undo", "--base-revision", &rev])["ok"], true);
    let undone = run(&["timeline", "document"])["result"].clone();
    assert_eq!(undone["words"], before["words"]);
    assert_eq!(undone["timeline"]["sampleCount"], 19200);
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
        run(&["timeline", "document"])["result"]["words"],
        inserted["words"]
    );
}

#[test]
fn timeline_delete_and_move_record_the_same_document_traces_as_text_patches() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("three.mkv");
    mix_fixture(&source);
    let project = temp.path().join("trace.sqlite");
    let command = temp.path().join("command.json");
    let run = |args: &[&str]| {
        let mut all = vec!["--project", project.to_str().unwrap()];
        all.extend(args);
        cli(&all)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", source.to_str().unwrap()])["ok"],
        true
    );
    let input = command.to_str().unwrap();
    std::fs::write(&command,r#"{"words":[{"id":"1","text":"保留","startUs":0,"endUs":40000},{"id":"2","text":"删我","startUs":40000,"endUs":80000},{"id":"3","text":"可移动","startUs":80000,"endUs":120000}]}"#).unwrap();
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
    let doc = || run(&["timeline", "document"])["result"].clone();
    let before = doc();
    let edit = |revision: &Value, data: &str| {
        std::fs::write(&command, data).unwrap();
        let result = run(&[
            "timeline",
            "edit",
            "--base-revision",
            &revision.to_string(),
            "--input",
            input,
        ]);
        assert_eq!(result["ok"], true, "{result}");
    };
    edit(
        &before["revision"],
        r#"{"op":"delete_ranges","ranges":[{"start":1920,"end":3840}]}"#,
    );
    let cut = doc();
    assert_eq!(
        cut["editTraces"],
        serde_json::json!([{"frame":1920,"kind":"delete","text":"删我","deleteId":"delete-1-0","canRestore":true}])
    );
    edit(
        &cut["revision"],
        r#"{"op":"move_range","start":1920,"end":3840,"before":0}"#,
    );
    let moved = doc();
    let destination = moved["editTraces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|trace| trace["kind"] == "move")
        .unwrap();
    assert_eq!(destination["frame"], 0);
    assert_eq!(destination["text"], "可移动");
    assert_eq!(destination["fromFrame"], 3840);
    assert_eq!(destination["canRestore"], true);
    let move_id = destination["moveId"].as_str().unwrap().to_owned();
    assert_eq!(
        run(&[
            "edit",
            "undo",
            "--base-revision",
            &moved["revision"].to_string()
        ])["ok"],
        true
    );
    let undone = doc();
    assert_eq!(undone["editTraces"], cut["editTraces"]);
    assert_eq!(
        run(&[
            "edit",
            "redo",
            "--base-revision",
            &undone["revision"].to_string()
        ])["ok"],
        true
    );
    let redone = doc();
    assert_eq!(redone["editTraces"], moved["editTraces"]);
    // An unrelated cut shifts the old destination. Restoration must preserve it.
    edit(
        &redone["revision"],
        r#"{"op":"delete_ranges","ranges":[{"start":7680,"end":8160}]}"#,
    );
    let unrelated = doc();
    let restore = serde_json::json!({"op":"restore_move","moveId":move_id}).to_string();
    edit(&unrelated["revision"], &restore);
    let restored = doc();
    assert_eq!(
        restored["timeline"]["sampleCount"],
        unrelated["timeline"]["sampleCount"]
    );
    assert_eq!(restored["words"][0]["text"], "保留");
    assert_eq!(restored["words"][1]["text"], "可移动");
    assert!(
        !restored["editTraces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|trace| trace["kind"] == "move")
    );
    assert_eq!(
        run(&[
            "edit",
            "undo",
            "--base-revision",
            &restored["revision"].to_string()
        ])["ok"],
        true
    );
    let redone = doc();
    edit(
        &redone["revision"],
        r#"{"op":"delete_ranges","ranges":[{"start":480,"end":960}]}"#,
    );
    let partial = doc();
    std::fs::write(&command, &restore).unwrap();
    let rejected = run(&[
        "timeline",
        "edit",
        "--base-revision",
        &partial["revision"].to_string(),
        "--input",
        input,
    ]);
    assert_eq!(rejected["error"]["code"], "MOVE_RESTORE_CONFLICT");
    assert_eq!(doc()["revision"], partial["revision"]);

    assert!(
        partial["editTraces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|trace| trace["frame"] == 480
                && trace["kind"] == "delete_partial"
                && trace["text"] == "剪口经过未完整对齐的字幕"
                && trace["canRestore"] == true
                && trace["deleteId"].is_string())
    );
    assert!(
        !partial["editTraces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|trace| { trace["kind"] == "delete" && trace["text"] == "可移动" })
    );
    edit(
        &partial["revision"],
        r#"{"op":"insert_asset","assetId":"asset-1","atFrame":0}"#,
    );
    assert!(
        doc()["editTraces"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!({
                "frame":0,"kind":"insert","text":"three.mkv"
            }))
    );
}

#[test]
fn snapshots_reuse_payload_and_restore_transcript_as_a_new_revision() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let path = root.join("versions.podedit");
    let media = root.join("test.mkv");
    let input = root.join("words.json");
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
    let put = |text| {
        std::fs::write(
            &input,
            serde_json::json!({"words":[{"id":"first","text":text,"startUs":0,"endUs":120000}]})
                .to_string(),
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
    };
    put("原始文稿");
    run(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    let first = run(&["snapshot", "create", "--text", "初稿"]);
    let same = run(&["snapshot", "create", "--text", "试剪基线"]);
    assert!(first["addedBytes"].as_u64().unwrap() > 0);
    assert_eq!(first["alignmentPending"], 1);
    assert_eq!(same["addedBytes"], 0);
    let current = run(&["timeline", "document"])["revision"].to_string();
    let original_audio = root.join("original.wav");
    let restored_audio = root.join("restored.wav");
    run(&[
        "timeline",
        "export",
        "--base-revision",
        &current,
        "--output",
        original_audio.to_str().unwrap(),
    ]);
    std::fs::write(
        &input,
        r#"{"op":"delete_ranges","ranges":[{"start":6000,"end":7200}]}"#,
    )
    .unwrap();
    run(&[
        "timeline",
        "edit",
        "--base-revision",
        &current,
        "--input",
        input.to_str().unwrap(),
    ]);
    put("修改后文稿");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("UPDATE speech_chunks SET status='done'", [])
        .unwrap();
    let version = run(&["document", "info"])["revision"].as_u64().unwrap();
    run(&[
        "snapshot",
        "restore",
        "--id",
        &first["id"].to_string(),
        "--base-revision",
        &version.to_string(),
    ]);
    assert!(run(&["document", "info"])["revision"].as_u64().unwrap() > version);
    assert_eq!(
        run(&["document", "read"])["paragraphs"][0]["text"],
        "原始文稿"
    );
    assert_eq!(run(&["snapshot", "list"]).as_array().unwrap().len(), 3);
    let status = run(&["speech", "status"]);
    assert_eq!(status[0]["paused"], true);
    assert!(status[0]["queued"].as_i64().unwrap() > 0);
    let restored = run(&["timeline", "document"])["revision"].to_string();
    run(&[
        "timeline",
        "export",
        "--base-revision",
        &restored,
        "--output",
        restored_audio.to_str().unwrap(),
    ]);
    assert_eq!(
        std::fs::read(original_audio).unwrap(),
        std::fs::read(restored_audio).unwrap()
    );
    assert_eq!(
        run(&[
            "snapshot",
            "delete",
            "--id",
            &same["id"].to_string(),
            "--apply"
        ])["releasedBytes"],
        0
    );
}
