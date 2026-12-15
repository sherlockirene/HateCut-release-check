#[test]
fn moving_audio_changes_playback_samples_and_undo_restores_the_old_sequence() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("project.sqlite");
    let audio = folder.path().join("source.mkv");
    mix_fixture(&audio);
    let run = |args: &[&str]| {
        let mut all = vec!["--project", project.to_str().unwrap()];
        all.extend(args);
        let reply = cli(&all);
        assert_eq!(reply["ok"], true, "{reply}");
        reply["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", audio.to_str().unwrap()]);
    let preview = |name: &str, revision: &str, start: &str, end: &str, track: &str| {
        let file = folder.path().join(name);
        run(&[
            "wave",
            "preview",
            "--asset",
            "asset-1",
            "--base-revision",
            revision,
            "--start-us",
            start,
            "--end-us",
            end,
            "--stream",
            track,
            "--output",
            file.to_str().unwrap(),
        ]);
        std::fs::read(file).unwrap()
    };
    let moved = run(&[
        "wave",
        "move",
        "--asset",
        "asset-1",
        "--base-revision",
        "0",
        "--start-us",
        "100000",
        "--end-us",
        "200000",
        "--before-us",
        "0",
    ]);
    assert_eq!(moved["sampleCount"], 19_200);
    let relocated = preview("relocated.wav", "1", "0", "100000", "1");
    run(&["edit", "undo", "--base-revision", "1"]);
    assert_eq!(
        relocated,
        preview("reference.wav", "2", "100000", "200000", "1")
    );
    assert_ne!(relocated, preview("restored.wav", "2", "0", "100000", "1"));
}

#[test]
fn waveform_edit_reopens_undoes_and_exports_the_same_samples_as_preview() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.mkv");
    mix_fixture(&file);
    let database = dir.path().join("project.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", database.to_str().unwrap()];
        values.extend_from_slice(args);
        cli(&values)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", file.to_str().unwrap()])["ok"],
        true
    );
    let cut = run(&[
        "wave",
        "delete",
        "--asset",
        "asset-1",
        "--base-revision",
        "0",
        "--start-us",
        "50000",
        "--end-us",
        "100000",
    ]);
    assert_eq!(cut["result"]["sampleCount"], 16800, "{cut}");
    let mute = run(&[
        "wave",
        "mute",
        "--asset",
        "asset-1",
        "--stream",
        "1",
        "--base-revision",
        "1",
        "--start-us",
        "100000",
        "--end-us",
        "150000",
        "--keep-streams",
        "2",
    ]);
    assert_eq!(mute["result"]["sampleCount"], 16800, "{mute}");
    assert_eq!(
        run(&["wave", "read", "--asset", "asset-1"])["result"],
        mute["result"]
    );
    let output = dir.path().join("export.wav");
    let preview = dir.path().join("preview.wav");
    assert_eq!(
        run(&[
            "wave",
            "export",
            "--asset",
            "asset-1",
            "--base-revision",
            "2",
            "--output",
            output.to_str().unwrap()
        ])["ok"],
        true
    );
    assert_eq!(
        run(&[
            "wave",
            "preview",
            "--asset",
            "asset-1",
            "--base-revision",
            "2",
            "--start-us",
            "0",
            "--end-us",
            "350000",
            "--output",
            preview.to_str().unwrap()
        ])["ok"],
        true
    );
    assert_eq!(
        std::fs::read(output).unwrap(),
        std::fs::read(preview).unwrap()
    );
    let isolated = dir.path().join("isolated.wav");
    assert_eq!(
        run(&[
            "wave",
            "export",
            "--asset",
            "asset-1",
            "--stream",
            "1",
            "--base-revision",
            "2",
            "--output",
            isolated.to_str().unwrap()
        ])["ok"],
        true
    );
    let bytes = std::fs::read(isolated).unwrap();
    let data = bytes.windows(4).position(|part| part == b"data").unwrap() + 8;
    assert!(
        bytes[data + 4800 * 4..data + 7200 * 4]
            .iter()
            .all(|byte| *byte == 0)
    );
    assert!(bytes[data + 7300 * 4..].iter().any(|byte| *byte != 0));
    assert_eq!(
        run(&["edit", "undo", "--base-revision", "2"])["result"]["revision"],
        3
    );
    assert_eq!(
        run(&["wave", "read", "--asset", "asset-1"])["result"]["mutes"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        run(&[
            "wave",
            "delete",
            "--asset",
            "asset-1",
            "--base-revision",
            "2",
            "--start-us",
            "0",
            "--end-us",
            "100000"
        ])["error"]["code"],
        "VERSION_CONFLICT"
    );
}

#[test]
fn agent_waveform_intent_requires_approval_and_then_applies_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    mix_fixture(&source);
    let database = dir.path().join("project.sqlite");
    let intent = dir.path().join("intent.json");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", database.to_str().unwrap()];
        values.extend_from_slice(args);
        cli(&values)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", source.to_str().unwrap()])["ok"],
        true
    );
    std::fs::write(&intent, r#"{"baseRevision":0,"title":"剪去一段","operations":[{"op":"wave_delete","assetId":"asset-1","startUs":50000,"endUs":100000}]}"#).unwrap();
    let submitted = run(&["intent", "submit", "--input", intent.to_str().unwrap()]);
    assert_eq!(submitted["ok"], true, "{submitted}");
    assert_eq!(
        run(&["edit", "apply", "--intent", "1"])["error"]["code"],
        "INTENT_NOT_APPROVED"
    );
    assert_eq!(
        run(&["wave", "read", "--asset", "asset-1"])["result"]["sampleCount"],
        19200
    );
    assert_eq!(run(&["intent", "approve", "--intent", "1"])["ok"], true);
    assert_eq!(run(&["edit", "apply", "--intent", "1"])["ok"], true);
    assert_eq!(
        run(&["wave", "read", "--asset", "asset-1"])["result"]["sampleCount"],
        16800
    );
}

#[test]
fn primary_is_versioned_and_undo_restores_original_pcm() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    mix_fixture(&source);
    let database = dir.path().join("project.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", database.to_str().unwrap()];
        values.extend_from_slice(args);
        cli(&values)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", source.to_str().unwrap()])["ok"],
        true
    );
    let render = |name: &str, revision: &str| {
        let output = dir.path().join(name);
        let result = run(&[
            "wave",
            "preview",
            "--asset",
            "asset-1",
            "--base-revision",
            revision,
            "--start-us",
            "130000",
            "--end-us",
            "200000",
            "--output",
            output.to_str().unwrap(),
        ]);
        (result, output)
    };
    let (old, first) = render("first.wav", "0");
    assert_eq!(old["ok"], true);
    assert_eq!(
        run(&[
            "asset",
            "set-primary",
            "--asset",
            "asset-1",
            "--primary-stream",
            "2"
        ])["ok"],
        true
    );
    assert_eq!(
        render("stale.wav", "0").0["error"]["code"],
        "VERSION_CONFLICT"
    );
    let (current, second) = render("second.wav", "1");
    assert_eq!(current["ok"], true);
    assert_ne!(
        std::fs::read(&first).unwrap(),
        std::fs::read(second).unwrap()
    );
    assert_eq!(
        run(&["edit", "undo", "--base-revision", "1"])["result"]["revision"],
        2
    );
    let (restored, third) = render("third.wav", "2");
    assert_eq!(restored["ok"], true);
    assert_eq!(std::fs::read(first).unwrap(), std::fs::read(third).unwrap());
    assert_eq!(
        run(&["edit", "redo", "--base-revision", "2"])["result"]["revision"],
        3
    );
    assert_eq!(
        run(&["asset", "list"])["result"]["assets"][0]["media"]["primaryStreamIndex"],
        2
    );
}

#[test]
fn word_and_waveform_deletions_share_a_revision_and_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    mix_fixture(&source);
    let database = dir.path().join("project.sqlite");
    let doc = dir.path().join("document.json");
    let words = dir.path().join("selection.json");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", database.to_str().unwrap()];
        values.extend_from_slice(args);
        cli(&values)
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", source.to_str().unwrap()]);
    std::fs::write(
        &doc,
        r#"{"words":[{"id":"sentence","text":"这是一句","startUs":100000,"endUs":200000}]}"#,
    )
    .unwrap();
    std::fs::write(&words, r#"["sentence"]"#).unwrap();
    assert_eq!(
        run(&[
            "track",
            "put-document",
            "--asset",
            "asset-1",
            "--stream",
            "0",
            "--input",
            doc.to_str().unwrap()
        ])["ok"],
        true
    );
    let current = run(&["wave", "read", "--asset", "asset-1"])["result"]["revision"]
        .as_u64()
        .unwrap();
    let cut = run(&[
        "wave",
        "delete",
        "--asset",
        "asset-1",
        "--base-revision",
        &current.to_string(),
        "--start-us",
        "0",
        "--end-us",
        "50000",
    ]);
    assert_eq!(cut["result"]["sampleCount"], 16800);
    let previous_document = run(&[
        "track",
        "read-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
    ]);
    assert_eq!(previous_document["ok"], true, "{previous_document}");
    std::fs::write(&words, r#"["sentence","missing-word"]"#).unwrap();
    let invalid = run(&[
        "track",
        "delete-words",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--base-revision",
        &(current + 1).to_string(),
        "--input",
        words.to_str().unwrap(),
    ]);
    assert_eq!(invalid["error"]["code"], "UNKNOWN_RANGE");
    assert_eq!(
        run(&["wave", "read", "--asset", "asset-1"])["result"],
        cut["result"]
    );
    assert_eq!(
        run(&[
            "track",
            "read-document",
            "--asset",
            "asset-1",
            "--stream",
            "0"
        ])["result"],
        previous_document["result"]
    );
    std::fs::write(&words, r#"["sentence"]"#).unwrap();
    let drop = run(&[
        "track",
        "delete-words",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--base-revision",
        &(current + 1).to_string(),
        "--input",
        words.to_str().unwrap(),
    ]);
    assert_eq!(drop["result"]["sampleCount"], 12000, "{drop}");
    assert_eq!(
        drop["result"]["kept"],
        serde_json::json!([{"start":2400,"end":4800},{"start":9600,"end":19200}])
    );
    assert_eq!(
        run(&["wave", "read", "--asset", "asset-1"])["result"],
        drop["result"]
    );
    assert_eq!(
        run(&[
            "edit",
            "undo",
            "--base-revision",
            &(current + 2).to_string()
        ])["ok"],
        true
    );
    assert_eq!(
        run(&["wave", "read", "--asset", "asset-1"])["result"]["sampleCount"],
        16800
    );
}

#[test]
fn nonzero_container_clock_and_delayed_stream_share_ripple_and_mute_positions() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("offset.mkv");
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.3:s=48000:d=0.5,asetnsamples=n=480",
            "-itsoffset",
            "0.07",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.1:s=48000:d=0.43,asetnsamples=n=480",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.2:s=48000:d=0.5,asetnsamples=n=480",
            "-map",
            "0:a",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-c:a",
            "pcm_s16le",
            "-metadata:s:a:0",
            "title=mix",
            "-output_ts_offset",
            "2",
        ])
        .arg(&input)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let probe = cli(&["media", "probe", "--input", input.to_str().unwrap()]);
    let info = &probe["result"];
    assert_eq!(info["startUs"], 2_000_000);
    assert_eq!(info["durationUs"], 500_000);
    assert_eq!(info["tracks"][1]["startPts"], 2070);
    assert_eq!(info["tracks"][1]["timeBase"], "1/1000");
    assert_eq!(info["tracks"][0]["role"], "mix");
    assert_eq!(info["tracks"][2]["role"], "unknown");

    let db = dir.path().join("project.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", db.to_str().unwrap()];
        values.extend_from_slice(args);
        let result = cli(&values);
        assert_eq!(result["ok"], true, "{result}");
        result["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", input.to_str().unwrap()]);
    let raw = dir.path().join("original.wav");
    run(&[
        "track",
        "preview",
        "--asset",
        "asset-1",
        "--stream",
        "1",
        "--start-us",
        "0",
        "--end-us",
        "500000",
        "--output",
        raw.to_str().unwrap(),
    ]);
    let original = read_stereo_frames(&raw);
    assert_eq!(original.len(), 12000);
    // Source audition retains its existing 24 kHz format. Resampling a step
    // rings near its boundary; the 48 kHz check below tests the exact frame.
    assert!(original[..1656].iter().all(|&value| value == 0));
    assert!(original[1680].abs() > 1000);

    let read = run(&["wave", "read", "--asset", "asset-1"]);
    let revision = read["revision"].to_string();
    let ripple = run(&[
        "wave",
        "delete",
        "--asset",
        "asset-1",
        "--base-revision",
        &revision,
        "--start-us",
        "10000",
        "--end-us",
        "30000",
    ]);
    assert_eq!(ripple["sampleCount"], 23040);
    let revision = ripple["revision"].to_string();
    let edited = dir.path().join("isolated.wav");
    run(&[
        "wave",
        "export",
        "--asset",
        "asset-1",
        "--base-revision",
        &revision,
        "--stream",
        "1",
        "--output",
        edited.to_str().unwrap(),
    ]);
    let isolated = read_stereo_frames(&edited);
    assert_eq!(isolated.len(), 23040);
    assert!(isolated[..2400].iter().all(|&value| value == 0));
    assert_ne!(isolated[2400], 0);

    let mute = run(&[
        "wave",
        "mute",
        "--asset",
        "asset-1",
        "--base-revision",
        &revision,
        "--stream",
        "1",
        "--start-us",
        "80000",
        "--end-us",
        "100000",
        "--keep-streams",
        "2",
    ]);
    assert_eq!(mute["sampleCount"], ripple["sampleCount"]);
    let revision = mute["revision"].to_string();
    let edited = dir.path().join("main.wav");
    run(&[
        "wave",
        "export",
        "--asset",
        "asset-1",
        "--base-revision",
        &revision,
        "--output",
        edited.to_str().unwrap(),
    ]);
    let main = read_stereo_frames(&edited);
    assert_eq!(main.len(), isolated.len());
    assert_eq!(main[3839], main[4800]);
    assert!(main[3840..4800].iter().all(|&value| value == main[3840]));
    assert_ne!(main[3840], main[3839]);
    let reference = dir.path().join("remaining.wav");
    run(&[
        "wave",
        "export",
        "--asset",
        "asset-1",
        "--base-revision",
        &revision,
        "--stream",
        "2",
        "--output",
        reference.to_str().unwrap(),
    ]);
    let remaining = read_stereo_frames(&reference);
    assert_eq!(main[3840..4800], remaining[3840..4800]);

    let document = dir.path().join("offset-document.json");
    let words = dir.path().join("offset-selection.json");
    std::fs::write(
        &document,
        r#"{"words":[{"id":"w1","text":"好","startUs":2110000,"endUs":2120000}]}"#,
    )
    .unwrap();
    std::fs::write(&words, r#"["w1"]"#).unwrap();
    run(&[
        "track",
        "put-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--input",
        document.to_str().unwrap(),
    ]);
    let revision = run(&["wave", "read", "--asset", "asset-1"])["revision"].to_string();
    let cut = run(&[
        "track",
        "delete-words",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--base-revision",
        &revision,
        "--input",
        words.to_str().unwrap(),
    ]);
    assert_eq!(
        cut["kept"],
        serde_json::json!([
            {"start": 0, "end": 480},
            {"start": 1440, "end": 5280},
            {"start": 5760, "end": 24000}
        ])
    );
}

#[test]
fn mix_stream_cannot_be_used_as_a_replacement_even_if_primary_changed() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("tracks.mkv");
    mix_fixture(&source);
    let db = dir.path().join("project.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", db.to_str().unwrap()];
        values.extend_from_slice(args);
        cli(&values)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    let asset = run(&[
        "asset",
        "add",
        "--input",
        source.to_str().unwrap(),
        "--primary-stream",
        "1",
    ]);
    assert_eq!(asset["ok"], true);
    let before = run(&["wave", "read", "--asset", "asset-1"]);
    let revision = before["result"]["revision"].to_string();
    let rejected = run(&[
        "wave",
        "mute",
        "--asset",
        "asset-1",
        "--base-revision",
        &revision,
        "--stream",
        "2",
        "--start-us",
        "0",
        "--end-us",
        "100000",
        "--keep-streams",
        "0",
    ]);
    assert_eq!(rejected["error"]["code"], "INVALID_MIX");
    assert_eq!(run(&["wave", "read", "--asset", "asset-1"]), before);
}

#[test]
fn legacy_timeline_migration_keeps_wave_state_and_undo_redo_without_advancing_revision() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("migration.mkv");
    mix_fixture(&source);
    let db = dir.path().join("migration.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", db.to_str().unwrap()];
        values.extend_from_slice(args);
        let result = cli(&values);
        assert_eq!(result["ok"], true, "{result}");
        result["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", source.to_str().unwrap()]);
    {
        let connection = rusqlite::Connection::open(&db).unwrap();
        let raw: String = connection
            .query_row("SELECT state FROM project", [], |row| row.get(0))
            .unwrap();
        let mut state: Value = serde_json::from_str(&raw).unwrap();
        let empty = state["current"]["draft"].clone();
        state["current"]["draft"]["wave"] = serde_json::json!({
            "asset-1": {"kept":[{"start":0,"end":2400},{"start":4800,"end":19200}],"mutes":[
                {"source":{"start":9600,"end":12000},"stream":1,"keepStreams":[2]}
            ]}
        });
        state["current"]["revision"] = 7.into();
        state["current"]["canUndo"] = true.into();
        state["undo"] = serde_json::json!([empty]);
        connection
            .execute("UPDATE project SET state = ?1", [state.to_string()])
            .unwrap();
        connection.pragma_update(None, "user_version", 0).unwrap();
    }
    let before = run(&["wave", "read", "--asset", "asset-1"]);
    let migrated = run(&["timeline", "read"]);
    assert_eq!(migrated["revision"], 7);
    assert_eq!(migrated["sampleCount"], 16800);
    assert_eq!(migrated["clips"][1]["sourceStartFrame"], 4800);
    assert_eq!(before["mutes"][0]["keepStreams"], serde_json::json!([2]));
    assert_eq!(
        run(&["edit", "undo", "--base-revision", "7"])["revision"],
        8
    );
    assert_eq!(run(&["timeline", "read"])["sampleCount"], 19200);
    assert_eq!(
        run(&["edit", "redo", "--base-revision", "8"])["revision"],
        9
    );
    assert_eq!(run(&["timeline", "read"])["clips"], migrated["clips"]);
    let connection = rusqlite::Connection::open(&db).unwrap();
    let version: u32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);
    let isolated: bool = connection
        .query_row(
            "SELECT json_type(state,'$.undo') IS NULL FROM project",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(isolated);
}
