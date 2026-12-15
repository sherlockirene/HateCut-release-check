#[test]
fn speech_alignment_borrows_only_available_neighbor_gaps_for_edge_overruns() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let source = root.join("source.wav");
    let project = root.join("project.podedit");
    let srt = root.join("fixture.srt");
    let adapter = root.join("speech.py");
    let config = root.join("speech.json");
    let calls = root.join("calls");
    assert!(
        Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:d=4"])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(&srt, "1\n00:00:00,100 --> 00:00:00,400\n前\n\n2\n00:00:00,500 --> 00:00:01,500\n好聊\n\n3\n00:00:01,670 --> 00:00:02,200\n后\n\n4\n00:00:02,300 --> 00:00:02,800\n坏啊\n\n5\n00:00:02,900 --> 00:00:03,500\n边界\n\n6\n00:00:03,600 --> 00:00:03,800\n尾\n").unwrap();
    std::fs::write(
        &adapter,
        r#"
import json, os, sys, wave
for line in sys.stdin:
    task = json.loads(line)
    assert task["op"] == "align"
    with wave.open(task["audio"], "rb") as audio:
        length = audio.getnframes() * 1000 // audio.getframerate()
    text = "".join(task["units"])
    with open(os.environ["ALIGN_CALLS"], "a") as log:
        log.write(f"{text} {length}\n")
    if text == "好聊":
        end = 1020 if length == 1000 else 1260
    else:
        end = length + 20
    items = [{"text": text[0], "startMs": 200, "endMs": 300},
             {"text": "错" if text == "坏啊" else text[1], "startMs": 500, "endMs": end}]
    print(json.dumps({"items": items}), flush=True)
"#,
    )
    .unwrap();
    std::fs::write(
        &config,
        serde_json::json!({
            "transcribe":{"program":"python3","args":[adapter],"model":"test-asr"},
            "align":{"program":"python3","args":[adapter],"model":"test-align"}
        })
        .to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", project.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .env("ALIGN_CALLS", &calls)
            .output()
            .unwrap();
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["ok"], true, "{args:?}: {result}");
        result["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", source.to_str().unwrap()]);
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
    let before = run(&["timeline", "document"]);
    let change = |op| run(&["speech", op, "--asset", "asset-1", "--stream", "0"]);
    change("pause");
    change("annotate");
    let queued = run(&[
        "speech",
        "retry",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--cue",
        "cue-2,cue-4,cue-5",
    ]);
    assert_eq!(queued[0]["manualQueued"], 3);
    assert_eq!(queued[0]["manualRunning"], 0);
    let paused = run(&["speech", "run"]);
    assert_eq!(paused[0]["paused"], true);
    assert_eq!(paused[0]["manualQueued"], 0);
    assert!(paused[0]["emotions"]["queued"].as_u64().unwrap() > 0);
    let after = run(&["timeline", "document"]);
    assert_eq!(after["audioRevision"], before["audioRevision"]);
    let source = run(&[
        "track",
        "read-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
    ]);
    let words = source["document"]["words"].as_array().unwrap();
    assert_eq!(words[2]["text"], "聊");
    assert_eq!(words[2]["endUs"], 1660000);
    assert_eq!(words[3]["startUs"], 1670000);
    let issues = run(&["speech", "cues"]);
    assert_eq!(issues[0]["reasonCode"], "unit_mismatch");
    assert_eq!(issues[1]["reasonCode"], "time_bounds");
    assert!(issues[1]["reason"].as_str().unwrap().contains("20 毫秒"));
    assert_eq!(
        std::fs::read_to_string(calls).unwrap(),
        "好聊 1000\n好聊 1270\n坏啊 500\n边界 600\n边界 800\n边界尾 1200\n"
    );
}

#[test]
fn speech_retry_repairs_a_shared_coarse_boundary_atomically() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let audio = root.join("seam.wav");
    let db = root.join("seam.podedit");
    let srt = root.join("seam.srt");
    let adapter = root.join("adapter.py");
    let config = root.join("config.json");
    assert!(
        Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:d=3"])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(
        &srt,
        "1\n00:00:00,500 --> 00:00:01,500\n好聊\n\n2\n00:00:01,500 --> 00:00:02,500\n然后\n",
    )
    .unwrap();
    std::fs::write(&adapter, r#"
import json, sys, wave
for line in sys.stdin:
    task = json.loads(line)
    assert task["op"] == "align"
    chars = "".join(task["units"])
    with wave.open(task["audio"], "rb") as audio:
        ms = audio.getnframes() * 1000 // audio.getframerate()
    times = [(300, 500), (1150, 1290), (1320, 1480), (1500, 1670)] if chars == "好聊然后" else [(100, 200), (800, ms + 35)]
    print(json.dumps({"items":[{"text":c, "startMs":s, "endMs":e} for c,(s,e) in zip(chars,times)]}),flush=True)
"#).unwrap();
    std::fs::write(
        &config,
        serde_json::json!({
            "transcribe":{"program":"python3","args":[adapter],"model":"test-asr"},
            "align":{"program":"python3","args":[adapter],"model":"test-align"}
        })
        .to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", db.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        reply["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", audio.to_str().unwrap()]);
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
    let before = run(&["timeline", "document"]);
    run(&["speech", "pause", "--asset", "asset-1", "--stream", "0"]);
    let single = run(&[
        "speech", "retry", "--asset", "asset-1", "--stream", "0", "--cue", "cue-1",
    ]);
    assert_eq!(single[0]["manualQueued"], 1);
    assert_eq!(run(&["speech", "run"])[0]["paused"], true);
    let after = run(&["timeline", "document"]);
    assert_eq!(after["audioRevision"], before["audioRevision"]);
    let words = after["words"].as_array().unwrap();
    assert_eq!(words.len(), 4);
    assert!(words.iter().all(|w| w["characterTimed"] == true));
    assert!(words[1]["endFrame"].as_u64().unwrap() > 72000);
    assert!(words[1]["endFrame"].as_u64().unwrap() <= words[2]["startFrame"].as_u64().unwrap());
}

#[test]
fn changing_asr_adapters_uses_the_same_overlap_and_preserves_distinct_repetitions() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let audio = root.join("continuous.wav");
    let adapter = root.join("asr.py");
    let config = root.join("speech.json");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=480:sample_rate=48000:duration=18"
            ])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(
        &adapter,
        r#"
import json, os, sys, wave
for line in sys.stdin:
    task = json.loads(line)
    if task["op"] == "align":
        items = []
    else:
        with wave.open(task["audio"], "rb") as audio:
            ms = audio.getnframes() * 1000 // audio.getframerate()
        with open(os.environ["ASR_WINDOWS"], "a") as log:
            log.write(f"{sys.argv[1]} {ms}\n")
        if ms > 10000:
            items = [{"text":"好","startMs":15100,"endMs":15300},
                     {"text":"好","startMs":15900,"endMs":16100}]
        else:
            items = [{"text":"好","startMs":500,"endMs":700}]
    print(json.dumps({"items":items}),flush=True)
"#,
    )
    .unwrap();
    let log = root.join("windows");
    for provider in ["asr-a", "asr-b", "legacy-a", "legacy-b"] {
        let project = root.join(format!("{provider}.podedit"));
        std::fs::write(&config, serde_json::json!({
            "transcribe":{"program":"python3","args":[adapter.to_str().unwrap(),provider],"model":provider},
            "align":{"program":"python3","args":[adapter],"model":"test-align"}
        }).to_string()).unwrap();
        let run = |args: &[&str]| {
            let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
                .args(["--project", project.to_str().unwrap()])
                .args(args)
                .env("PODCAST_SPEECH_CONFIG", &config)
                .env("ASR_WINDOWS", &log)
                .output()
                .unwrap();
            let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(reply["ok"], true, "{args:?}: {reply}");
            reply["result"].clone()
        };
        run(&["project", "create"]);
        run(&["asset", "add", "--input", audio.to_str().unwrap()]);
        run(&["speech", "prepare"]);
        // Preserve the v1 contract for projects whose 16 s jobs were already saved.
        if provider.starts_with("legacy") {
            let db = rusqlite::Connection::open(&project).unwrap();
            db.execute_batch(
                "UPDATE speech_chunks SET end_us=16000000 WHERE id=1;
                UPDATE speech_asr_windows SET version=1;
                INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues)
                SELECT asset,stream,16000000,18000000,source,cues FROM speech_chunks WHERE id=1;
                INSERT INTO speech_asr_windows VALUES(2,1);",
            )
            .unwrap();
        }
        run(&["speech", "run"]);
        let result = run(&[
            "track",
            "read-document",
            "--asset",
            "asset-1",
            "--stream",
            "0",
        ]);
        let words = result["document"]["words"].as_array().unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[0]["startUs"], 15100000);
        assert_eq!(words[1]["startUs"], 15900000);
        assert!(words.iter().all(|word| word["text"] == "好"));
    }
    assert_eq!(
        std::fs::read_to_string(log).unwrap(),
        "asr-a 18000\nasr-b 18000\nlegacy-a 16600\nlegacy-a 2600\nlegacy-b 16600\nlegacy-b 2600\n"
    );
}

#[test]
fn speech_emotion_analysis_preserves_existing_text_and_audio_revision() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let source = root.join("source.mkv");
    mix_fixture(&source);
    let project = root.join("notes.podedit");
    let input = root.join("input.json");
    let worker = root.join("worker.py");
    let config = root.join("speech.json");
    std::fs::write(
        &worker,
        r#"
import json, sys
for line in sys.stdin:
    print(json.dumps({"items":[{"text":"替代文本","startMs":0,"endMs":200}],
        "annotations":[{"kind":"emotion","value":"happy","startMs":0,"endMs":200}]}), flush=True)
"#,
    )
    .unwrap();
    let profile = serde_json::json!({"program":"python3","args":[worker],"model":"test-emotions"});
    std::fs::write(
        &config,
        serde_json::json!({"transcribe":profile,"align":profile}).to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", project.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        reply["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", source.to_str().unwrap()]);
    std::fs::write(&input, r#"{"words":[{"id":"w1","text":"原有文稿","startUs":0,"endUs":100000},{"id":"w2","text":"另一句","startUs":220000,"endUs":300000}]}"#).unwrap();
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
    std::fs::write(
        &input,
        r#"[{"id":"first","sourceId":"asset-1","sourceStartFrame":0,"sourceEndFrame":14400}]"#,
    )
    .unwrap();
    run(&[
        "timeline",
        "compose",
        "--base-revision",
        "1",
        "--input",
        input.to_str().unwrap(),
    ]);
    run(&["speech", "pause", "--asset", "asset-1", "--stream", "0"]);
    let before = run(&["timeline", "document"]);
    run(&["speech", "annotate", "--asset", "asset-1", "--stream", "0"]);
    run(&["speech", "annotate", "--asset", "asset-1", "--stream", "0"]);
    assert_eq!(run(&["speech", "run"])[0]["emotions"]["queued"], 1);
    run(&["speech", "resume", "--asset", "asset-1", "--stream", "0"]);
    let status = run(&["speech", "run"]);
    assert_eq!(status[0]["emotions"]["done"], 1);
    let after = run(&["timeline", "document"]);
    assert_eq!(after["audioRevision"], before["audioRevision"]);
    assert_eq!(after["revision"], before["revision"]);
    assert_eq!(after["words"][0]["text"], "原有文稿");
    assert_eq!(after["words"][0]["emotion"]["emotion"], "happy");
    let patch = run(&[
        "timeline",
        "changes",
        "--after",
        &before["change"].to_string(),
    ]);
    assert_eq!(patch["reset"], false);
    assert_eq!(
        patch["changes"][0]["words"],
        serde_json::json!([after["words"][0]])
    );
    assert_eq!(before["words"][1], after["words"][1]);
    let read = run(&["document", "read", "--emotion", "happy", "--max-chars", "2"]);
    assert_eq!(read["totalChars"], 4);
    assert_eq!(read["paragraphs"][0]["text"], "原有");
    let read = run(&[
        "document",
        "read",
        "--emotion",
        "happy",
        "--cursor",
        read["nextCursor"].as_str().unwrap(),
    ]);
    assert_eq!(read["paragraphs"][0]["text"], "文稿");
    assert_eq!(
        run(&["document", "read", "--emotion", "sad"])["totalChars"],
        0
    );
}

#[test]
fn punctuation_restores_existing_words_without_shifting_audio() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let source = root.join("source.mkv");
    mix_fixture(&source);
    let project = root.join("punctuation.podedit");
    let input = root.join("input.json");
    let config = root.join("speech.json");
    let worker = root.join("punctuate.py");
    std::fs::write(
        &worker,
        r#"
import json, sys
for line in sys.stdin:
    job = json.loads(line)
    assert job == {"op": "punctuate", "text": "嗯嗯二三次"}
    print(json.dumps({"text":"嗯嗯，二三次。"}), flush=True)
"#,
    )
    .unwrap();
    let profile = serde_json::json!({"program":"python3","args":[worker],"model":"test"});
    std::fs::write(
        &config,
        serde_json::json!({
            "transcribe":profile, "align":profile, "punctuate":profile
        })
        .to_string(),
    )
    .unwrap();
    let call = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", project.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        reply["result"].clone()
    };
    call(&["project", "create"]);
    call(&["asset", "add", "--input", source.to_str().unwrap()]);
    std::fs::write(&input, r#"{"words":[{"id":"1","text":"嗯嗯","startUs":0,"endUs":100000,"characterTimed":true},{"id":"2","text":"二三次","startUs":120000,"endUs":300000,"characterTimed":true}]}"#).unwrap();
    call(&[
        "track",
        "put-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--input",
        input.to_str().unwrap(),
    ]);
    std::fs::write(
        &input,
        r#"[{"id":"first","sourceId":"asset-1","sourceStartFrame":0,"sourceEndFrame":14400}]"#,
    )
    .unwrap();
    call(&[
        "timeline",
        "compose",
        "--base-revision",
        "1",
        "--input",
        input.to_str().unwrap(),
    ]);
    call(&["speech", "pause", "--asset", "asset-1", "--stream", "0"]);
    let before = call(&["timeline", "document"]);
    call(&["speech", "prepare"]);
    let db = rusqlite::Connection::open(&project).unwrap();
    let count = || {
        db.query_row(
            "SELECT count(*) FROM speech_chunks WHERE cues='{}' AND status='queued'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(count(), 0);
    call(&["speech", "punctuate", "--asset", "asset-1", "--stream", "0"]);
    db.execute(
        "UPDATE speech_chunks SET cues='[]',status='done' WHERE cues='{}'",
        [],
    )
    .unwrap();
    for _ in 0..2 {
        call(&["speech", "prepare"]);
    }
    assert_eq!(count(), 1);
    db.execute(
        "UPDATE speech_chunks SET status='failed' WHERE cues='{}'",
        [],
    )
    .unwrap();
    for _ in 0..2 {
        call(&["speech", "punctuate", "--asset", "asset-1", "--stream", "0"]);
    }
    assert_eq!(call(&["speech", "run"])[0]["punctuation"]["queued"], 1);
    call(&["speech", "resume", "--asset", "asset-1", "--stream", "0"]);
    let status = call(&["speech", "run"]);
    assert_eq!(status[0]["punctuation"]["done"], 1);
    let after = call(&["timeline", "document"]);
    assert_eq!(after["revision"], before["revision"]);
    assert_eq!(after["audioRevision"], before["audioRevision"]);
    assert_ne!(after["change"], before["change"]);
    assert_eq!(after["words"][0]["text"], "嗯嗯，");
    assert_eq!(after["words"][1]["text"], "二三次。");
    let patch = call(&[
        "timeline",
        "changes",
        "--after",
        &before["change"].to_string(),
    ]);
    assert_eq!(patch["reset"], false);
    assert_eq!(patch["changes"][0]["speech"]["stream"], 0);
    assert_eq!(patch["changes"][0]["baseChange"], before["change"]);
    assert_eq!(patch["changes"][0]["change"], after["change"]);
    assert_eq!(patch["changes"][0]["words"], after["words"]);
    for field in ["id", "startFrame", "endFrame", "characterTimed"] {
        for position in 0..2 {
            assert_eq!(
                after["words"][position][field],
                before["words"][position][field]
            );
        }
    }
    assert_eq!(
        call(&["document", "read"])["paragraphs"][0]["text"],
        "嗯嗯，二三次。"
    );
}

#[test]
fn negative_model_time_keeps_other_cues_in_the_same_batch() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let project = root.join("negative.podedit");
    let audio = root.join("source.mkv");
    let input = root.join("srt.json");
    let worker = root.join("align.py");
    let config = root.join("speech.json");
    mix_fixture(&audio);
    std::fs::write(&input, r#"{"words":[{"id":"bad","text":"坏","startUs":0,"endUs":100000},{"id":"good","text":"好","startUs":180000,"endUs":300000}]}"#).unwrap();
    std::fs::write(
        &worker,
        r#"
import json, sys
for line in sys.stdin:
    job = json.loads(line)
    print(json.dumps({"items":[{"text":unit,"startMs": -10 if unit == "坏" else 200,
        "endMs":60 if unit == "坏" else 260} for unit in job["units"]]}), flush=True)
"#,
    )
    .unwrap();
    let profile = serde_json::json!({"program":"python3","args":[worker],"model":"test"});
    std::fs::write(
        &config,
        serde_json::json!({"transcribe":profile,"align":profile}).to_string(),
    )
    .unwrap();
    let call = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", project.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        reply["result"].clone()
    };
    call(&["project", "create"]);
    call(&["asset", "add", "--input", audio.to_str().unwrap()]);
    call(&[
        "track",
        "put-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--input",
        input.to_str().unwrap(),
    ]);
    call(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    let status = call(&["speech", "run"]);
    assert_eq!(status[0]["failed"], 0);
    let document = call(&[
        "track",
        "read-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
    ]);
    assert!(
        !document["document"]["words"][0]["characterTimed"]
            .as_bool()
            .unwrap_or(false)
    );
    assert_eq!(document["document"]["words"][1]["characterTimed"], true);
    assert_eq!(call(&["speech", "cues"])[0]["cueId"], "bad");
}
