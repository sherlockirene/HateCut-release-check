#[test]
fn speech_jobs_persist_and_publish_word_timing_without_losing_marks() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let source = root.join("source.mkv");
    let project = root.join("project.sqlite");
    let subtitle = root.join("source.srt");
    mix_fixture(&source);
    std::fs::write(&subtitle, "1\n00:00:00,000 --> 00:00:00,100\n我也。\n").unwrap();
    let adapter = root.join("adapter.py");
    std::fs::write(
        &adapter,
        r#"
import json, os, sys, wave, time
from pathlib import Path
for line in sys.stdin:
    task = json.loads(line)
    with wave.open(task["audio"], "rb") as proxy:
        assert (proxy.getnchannels(), proxy.getsampwidth(), proxy.getframerate()) == (1, 2, 16000)
        assert Path(task["audio"]).stat().st_size == 44 + proxy.getnframes() * 2
    if task["op"] == "align":
        unit = task["units"]
        with open(os.environ["SPEECH_TEST_LOG"], "a", encoding="utf-8") as log:
            log.write("".join(unit) + "\n")
        gate = os.environ.get("SPEECH_TEST_GATE")
        if gate:
            deadline = time.monotonic() + 6
            while not Path(gate).exists() and time.monotonic() < deadline:
                time.sleep(0.015)
        result = [{"text": x, "startMs": i*30, "endMs": (i+1)*30} for i,x in enumerate(unit)]
    else:
        result = [{"text": "然后", "startMs": 0, "endMs": 55}]
    print(json.dumps({"items": result}), flush=True)
"#,
    )
    .unwrap();
    let config = root.join("speech.json");
    std::fs::write(
        &config,
        serde_json::json!({
            "transcribe": {"program":"python3","args":["-u",adapter],"model":"test-asr"},
            "align": {"program":"python3","args":["-u",adapter],"model":"test-align"}
        })
        .to_string(),
    )
    .unwrap();
    let log = root.join("worker.log");
    let run = |args: &[&str]| {
        let process = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", project.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .env("SPEECH_TEST_LOG", &log)
            .output()
            .unwrap();
        serde_json::from_slice::<Value>(&process.stdout).unwrap()
    };
    let ok = |args: &[&str]| {
        let data = run(args);
        assert_eq!(data["ok"], true, "{args:?}: {data}");
        data["result"].clone()
    };
    ok(&["project", "create"]);
    ok(&["asset", "add", "--input", source.to_str().unwrap()]);
    ok(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    assert_eq!(ok(&["speech", "status"])[0]["queued"], 1);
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
    assert!(
        ok(&["timeline", "document"])["words"][0]
            .get("characterTimed")
            .is_none()
    );
    assert_eq!(ok(&["speech", "status"]), serde_json::json!([]));
    let mark = root.join("mark.json");
    std::fs::write(&mark, r#"{"id":"kept","type":"quote","origin":"user","anchor":{"scope":"source","ids":["cue-1"]}}"#).unwrap();
    let revision = ok(&["project", "status"])["revision"].to_string();
    ok(&[
        "track",
        "add-mark",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--base-revision",
        &revision,
        "--input",
        mark.to_str().unwrap(),
    ]);
    let original_audio_revision = ok(&["timeline", "document"])["audioRevision"]
        .as_u64()
        .expect("timeline exposes the audio version");
    assert_eq!(ok(&["speech", "prepare"])[0]["queued"], 1);
    assert_eq!(ok(&["speech", "prepare"])[0]["queued"], 1);
    ok(&["speech", "cancel", "--asset", "asset-1", "--stream", "0"]);
    ok(&["speech", "run"]);
    assert_eq!(
        ok(&["timeline", "document"])["words"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    ok(&["speech", "retry", "--asset", "asset-1", "--stream", "0"]);
    let gate = root.join("release-alignment");
    let mut aligning = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .args(["--project", project.to_str().unwrap(), "speech", "run"])
        .env("PODCAST_SPEECH_CONFIG", &config)
        .env("SPEECH_TEST_LOG", &log)
        .env("SPEECH_TEST_GATE", &gate)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    let active = loop {
        let status = ok(&["speech", "status"]);
        if let Some(intervals) = status[0].get("aligning") {
            break Some(intervals.clone());
        }
        if std::time::Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    };
    std::fs::write(&gate, "").unwrap();
    assert!(aligning.wait().unwrap().success());
    assert_eq!(
        active,
        Some(serde_json::json!([{"startUs":0,"endUs":100000}]))
    );
    assert!(ok(&["speech", "status"])[0].get("aligning").is_none());
    let doc = ok(&["timeline", "document"]);
    assert_eq!(doc["audioRevision"], original_audio_revision);
    assert!(doc["revision"].as_u64().unwrap() > revision.parse::<u64>().unwrap());
    assert_eq!(doc["words"][0]["text"], "我");
    assert_eq!(doc["words"][1]["text"], "也。");
    assert_eq!(doc["words"][0]["characterTimed"], true);
    assert_eq!(doc["words"][1]["characterTimed"], true);
    // Pre-existing speech projects can have split IDs and no character timing flag.
    let db = rusqlite::Connection::open(&project).unwrap();
    db.execute(
        "UPDATE track_documents SET data=json_remove(data,'$.words[0].characterTimed','$.words[1].characterTimed') WHERE stream=0",
        [],
    ).unwrap();
    let reopened = ok(&["timeline", "document"]);
    assert_eq!(reopened["words"][0]["characterTimed"], true);
    assert_eq!(reopened["words"][1]["characterTimed"], true);

    assert_eq!(
        doc["marks"][0]["anchor"]["ids"].as_array().unwrap().len(),
        2
    );
    ok(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    assert_eq!(ok(&["speech", "status"])[0]["done"], 1);
    let patch = root.join("delete.json");
    std::fs::write(
        &patch,
        serde_json::json!({
            "baseRevision": doc["revision"], "baseChange": doc["change"],
            "operations": [{"op":"delete","at":{"quote":"我"}}]
        })
        .to_string(),
    )
    .unwrap();
    let patch = patch.to_str().unwrap();
    let plan = ok(&["document", "patch", "--input", patch]);
    ok(&[
        "document",
        "patch",
        "--input",
        patch,
        "--apply-plan",
        plan["plan"].as_str().unwrap(),
    ]);
    let edited = ok(&["timeline", "document"]);
    assert!(edited["audioRevision"].as_u64().unwrap() > original_audio_revision);
    assert_eq!(edited["words"][0]["text"], "也。");
    assert_eq!(edited["editTraces"][0]["text"], "我");
    ok(&["speech", "enqueue", "--asset", "asset-1", "--stream", "2"]);
    ok(&["speech", "run"]);
    let source = ok(&[
        "track",
        "read-document",
        "--asset",
        "asset-1",
        "--stream",
        "2",
    ]);
    assert_eq!(source["document"]["words"][0]["text"], "然");
    assert_eq!(source["document"]["words"][1]["text"], "后");
    let later = root.join("later.wav");
    assert!(
        Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:d=21",])
            .arg(&later)
            .status()
            .unwrap()
            .success()
    );
    ok(&["asset", "add", "--input", later.to_str().unwrap()]);
    std::fs::write(
        &subtitle,
        "1\n00:00:00,000 --> 00:00:00,100\n开头。\n\n2\n00:00:20,000 --> 00:00:20,100\n末尾。\n\n3\n00:00:20,300 --> 00:00:20,400\n再来。\n",
    )
    .unwrap();
    ok(&[
        "track",
        "import-srt",
        "--asset",
        "asset-2",
        "--stream",
        "0",
        "--input",
        subtitle.to_str().unwrap(),
    ]);
    ok(&["speech", "enqueue", "--asset", "asset-2", "--stream", "0"]);
    ok(&[
        "speech",
        "focus",
        "--asset",
        "asset-2",
        "--stream",
        "0",
        "--start-us",
        "20000000",
    ]);
    ok(&["speech", "run"]);
    assert_eq!(ok(&["speech", "status"])[2]["done"], 2);
    assert!(
        std::fs::read_to_string(log)
            .unwrap()
            .ends_with("末尾再来\n再来\n开头\n")
    );
}

#[test]
fn speech_prepare_queues_untranscribed_main_audio_without_restarting_cancelled_work() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("audio-only.podedit");
    let source = folder.path().join("audio.mkv");
    mix_fixture(&source);
    let run = |args: &[&str]| {
        let mut parameters = vec!["--project", project.to_str().unwrap()];
        parameters.extend(args);
        let answer = cli(&parameters);
        assert_eq!(answer["ok"], true, "{answer}");
        answer["result"].clone()
    };
    run(&["project", "create"]);
    let asset = run(&["asset", "add", "--input", source.to_str().unwrap()]);
    let stream = asset["media"]["primaryStreamIndex"].to_string();
    assert_eq!(run(&["speech", "status"]).as_array().unwrap().len(), 0);
    let prepared = run(&["speech", "prepare"]);
    assert_eq!(prepared[0]["kind"], "transcribe");
    assert_eq!(prepared[0]["queued"], 1);
    assert_eq!(run(&["speech", "prepare"]), prepared);
    run(&[
        "speech", "cancel", "--asset", "asset-1", "--stream", &stream,
    ]);
    let cancelled = run(&["speech", "prepare"]);
    assert_eq!(cancelled[0]["cancelled"], 1);
    assert_eq!(cancelled[0]["queued"], 0);
}

#[test]
fn audio_only_saves_transcript_before_alignment_and_reuses_it_after_cancel() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let source = root.join("source.mkv");
    let project = root.join("project.podedit");
    let adapter = root.join("speech.py");
    let config = root.join("speech.json");
    let gate = root.join("release");
    let log = root.join("asr");
    mix_fixture(&source);
    std::fs::write(
        &adapter,
        r#"
import json, os, sys, time
from pathlib import Path
for line in sys.stdin:
    task = json.loads(line)
    if task["op"] == "transcribe":
        assert Path(task["audio"]).is_file()
        with open(os.environ["ASR_LOG"], "a") as log:
            log.write("asr\n")
        items = [{"text":"我也", "startMs":0, "endMs":40},
                 {"text":"AI", "startMs":50, "endMs":90}]
    else:
        gate = Path(os.environ["ALIGN_GATE"])
        deadline = time.monotonic() + 8
        while not gate.exists() and time.monotonic() < deadline:
            time.sleep(.01)
        items = [{"text": x, "startMs": 20*i, "endMs":20*(i+1)}
                 for i,x in enumerate(task["units"])]
    print(json.dumps({"items":items}), flush=True)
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
    let command = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_podcastctl"));
        cmd.args(["--project", project.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .env("ASR_LOG", &log)
            .env("TMPDIR", root)
            .env("TMP", root)
            .env("ALIGN_GATE", &gate);
        cmd
    };
    let run = |args: &[&str]| {
        let output = command(args).output().unwrap();
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["ok"], true, "{args:?}: {result}");
        result["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", source.to_str().unwrap()]);
    run(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    let first_change = run(&["timeline", "document"])["change"].to_string();
    let mut worker = command(&["speech", "run"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let active = loop {
        if run(&["speech", "status"])[0].get("aligning").is_some() {
            break true;
        }
        if std::time::Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let status = run(&["speech", "status"]);
    assert_eq!(status[0]["runningKind"], "align");
    assert_eq!(status[0]["transcribePending"], 0);
    assert_eq!(status[0]["transcription"]["done"], 1);
    assert_eq!(status[0]["transcription"]["queued"], 0);
    assert_eq!(status[0]["alignment"]["running"], 1);
    // While alignment is blocked, only the 40 ms Chinese cue should have a
    // live WAV. A second, whole-chunk proxy would never reach the worker.
    let proxy_sizes = || {
        std::fs::read_dir(root)
            .unwrap()
            .map(Result::unwrap)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "wav"))
            .map(|entry| entry.metadata().unwrap().len())
            .collect::<Vec<_>>()
    };
    let active_proxies = proxy_sizes();
    let before = run(&["timeline", "document"]);
    let coarse = run(&["timeline", "changes", "--after", &first_change]);
    let searchable = run(&["document", "find", "--text", "我也"]);
    let source_view = run(&[
        "track",
        "read-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
    ]);
    run(&["speech", "cancel", "--asset", "asset-1", "--stream", "0"]);
    std::fs::write(&gate, "").unwrap();
    assert!(worker.wait().unwrap().success());
    assert!(active);
    assert_eq!(active_proxies, [44 + 40 * 32]);
    assert!(proxy_sizes().is_empty());
    assert_eq!(coarse["reset"], false);
    assert_eq!(coarse["changes"][0]["words"], before["words"]);
    assert_eq!(source_view["document"]["words"][0]["text"], "我也");
    assert_eq!(searchable["change"], before["change"]);
    assert_eq!(before["words"][0]["text"], "我也");
    assert_eq!(before["words"][1]["text"], "AI");
    assert_eq!(run(&["timeline", "document"])["words"], before["words"]);

    run(&["speech", "retry", "--asset", "asset-1", "--stream", "0"]);
    let status = run(&["speech", "run"]);
    let after = run(&["timeline", "document"]);
    assert_eq!(after["words"][0]["text"], "我");
    assert_eq!(after["words"][0]["characterTimed"], true);
    assert_eq!(after["words"][0]["endFrame"], 20 * 48);
    assert_eq!(after["words"][1]["text"], "也");
    assert_eq!(after["words"][1]["startFrame"], 20 * 48);
    assert_eq!(after["words"][1]["endFrame"], 40 * 48);
    assert_eq!(after["words"][2], before["words"][1]);
    let fine = run(&[
        "timeline",
        "changes",
        "--after",
        &before["change"].to_string(),
    ]);
    assert_eq!(fine["reset"], false);
    assert_eq!(
        fine["changes"][0]["remove"],
        serde_json::json!([before["words"][0]["id"]])
    );
    assert_eq!(
        fine["changes"][0]["words"],
        serde_json::json!([after["words"][0], after["words"][1]])
    );
    assert_eq!(after["audioRevision"], before["audioRevision"]);
    assert_eq!(status[0]["review"], 1);
    let cues = run(&["speech", "cues"]);
    assert_eq!(cues.as_array().unwrap().len(), 1);
    assert_eq!(cues[0]["reasonCode"], "unsupported_text");
    let cue = cues[0]["cueId"].as_str().unwrap();
    let retry = [
        "speech", "retry", "--asset", "asset-1", "--stream", "0", "--cue", cue,
    ];
    assert_eq!(run(&retry)[0]["queued"], 1);
    assert_eq!(run(&retry)[0]["queued"], 1);
    assert_eq!(run(&["speech", "cues"]), serde_json::json!([]));
    run(&["speech", "run"]);
    assert_eq!(
        run(&["speech", "cues"])[0]["reasonCode"],
        "unsupported_text"
    );
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "asr\n");

    // Simulate an older project's review block with the coarse document it already published.
    let db = rusqlite::Connection::open(&project).unwrap();
    db.execute("DELETE FROM speech_chunks WHERE cues!='[]'", [])
        .unwrap();
    db.execute("UPDATE speech_chunks SET status='review',error=NULL", [])
        .unwrap();
    run(&["speech", "retry", "--asset", "asset-1", "--stream", "0"]);
    run(&["speech", "run"]);
    assert_eq!(std::fs::read_to_string(log).unwrap(), "asr\n");
}

#[test]
fn speech_pause_resume_and_retry_failed_are_independent() {
    let fixture = tempfile::tempdir().unwrap();
    let project = fixture.path().join("state.podedit");
    let audio = fixture.path().join("source.mkv");
    mix_fixture(&audio);
    let call = |args: &[&str]| {
        let mut command = vec!["--project", project.to_str().unwrap()];
        command.extend_from_slice(args);
        cli(&command)
    };
    call(&["project", "create"]);
    call(&["asset", "add", "--input", audio.to_str().unwrap()]);
    call(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    let db = rusqlite::Connection::open(&project).unwrap();
    db.execute("INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues,status,error)
        SELECT asset,stream,start_us,end_us,source,'null','failed','模型无法读取这一段' FROM speech_chunks", []).unwrap();
    let change = |op| call(&["speech", op, "--asset", "asset-1", "--stream", "0"]);
    let paused = change("pause");
    assert_eq!(paused["ok"], true, "{paused}");
    assert_eq!(paused["result"][0]["paused"], true);
    assert_eq!(paused["result"][0]["failed"], 1);
    assert_eq!(paused["result"][0]["cancelled"], 0);
    assert_eq!(call(&["speech", "run"])["ok"], true);
    // A batch alignment dependency cannot bypass a track pause.
    db.execute(
        "INSERT INTO speech_priority SELECT id,1 FROM speech_chunks WHERE status='queued'",
        [],
    )
    .unwrap();
    let waiting = call(&["speech", "run"]);
    assert_eq!(waiting["result"][0]["queued"], 1, "{waiting}");
    assert_eq!(waiting["result"][0]["manualQueued"], 0);
    db.execute(
        "INSERT INTO speech_priority SELECT id,2 FROM speech_chunks WHERE status='failed'",
        [],
    )
    .unwrap();
    let retry = change("retry-failed");
    assert_eq!(retry["result"][0]["manualQueued"], 0);
    assert_eq!(call(&["speech", "run"])["result"][0]["queued"], 2);
    db.execute(
        "UPDATE speech_chunks SET status='failed' WHERE cues='null'",
        [],
    )
    .unwrap();
    let continued = change("resume");
    assert_eq!(continued["result"][0]["paused"], false);
    assert_eq!(continued["result"][0]["queued"], 1);
    assert_eq!(continued["result"][0]["failed"], 1);
    let retried = change("retry-failed");
    assert_eq!(retried["result"][0]["queued"], 2);
    assert_eq!(retried["result"][0]["failed"], 0);
    db.execute_batch("DROP TRIGGER speech_reset_priority; DROP TABLE speech_priority;")
        .unwrap();
    let legacy = call(&["speech", "status"]);
    assert_eq!(legacy["result"][0]["manualQueued"], 0);
    assert_eq!(legacy["result"][0]["manualRunning"], 0);
}

#[test]
fn speech_prepare_allows_writes_while_a_saved_project_is_being_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copy.podedit");
    let project = path.to_str().unwrap();
    assert_eq!(
        cli(&["--project", project, "project", "create"])["ok"],
        true
    );
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.pragma_update(None, "journal_mode", "DELETE").unwrap();
    }
    assert_eq!(
        cli(&["--project", project, "speech", "prepare"])["ok"],
        true
    );
    let reader = rusqlite::Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT state FROM project;")
        .unwrap();
    let writer = rusqlite::Connection::open(&path).unwrap();
    writer
        .busy_timeout(std::time::Duration::from_millis(50))
        .unwrap();
    writer
        .execute_batch("CREATE TABLE concurrent_write(id INTEGER)")
        .unwrap();
}

#[test]
fn dynamic_asr_plans_near_focus_and_preserves_source_duration() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("plan.podedit");
    let audio = root.join("voice.wav");
    let config = root.join("speech.json");
    let adapter = root.join("worker.py");
    let log = root.join("log");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=400:duration=74"
            ])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(&adapter,r#"
import json,sys,wave
for line in sys.stdin:
    r=json.loads(line)
    with wave.open(r['audio']) as f: ms=f.getnframes()//16
    with open(sys.argv[1],'a') as log: print(r['op'],ms,file=log)
    if r['op']=='vad':
        print(json.dumps({'spans':[{'startMs':0,'endMs':1800},{'startMs':2200,'endMs':ms}]}),flush=True)
    else:
        print('{"items":[]}',flush=True)
"#).unwrap();
    let profile = serde_json::json!({"program":"python3","args":[adapter,log],"model":"mock"});
    std::fs::write(
        &config,
        serde_json::json!({"transcribe":profile,"align":profile,"vad":profile}).to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", path.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["ok"], true, "{args:?} {reply}");
        reply["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", audio.to_str().unwrap()]);
    run(&["speech", "prepare"]);
    assert_eq!(
        run(&["speech", "models"]),
        serde_json::json!({"transcribe":"mock","align":"mock","vad":"mock","punctuate":null})
    );
    let at = run(&["speech", "status"]);
    assert_eq!(at[0]["transcriptionTotalUs"], 74000000);
    assert_eq!(at[0]["queued"], 1);
    run(&[
        "speech",
        "focus",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--start-us",
        "43000000",
    ]);
    let control = |op| run(&["speech", op, "--asset", "asset-1", "--stream", "0"]);
    control("pause");
    assert_eq!(run(&["speech", "run"])[0]["transcribedUs"], 0);
    assert!(!log.exists());
    control("resume");
    let result = run(&["speech", "run"]);
    assert_eq!(result[0]["transcribedUs"], 74000000, "{result}");
    let db = rusqlite::Connection::open(&path).unwrap();
    let spans = db
        .prepare("SELECT start_us,end_us FROM speech_chunks WHERE cues='[]' ORDER BY start_us")
        .unwrap()
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(spans.first().unwrap().0, 0);
    assert_eq!(spans.last().unwrap().1, 74000000);
    // The fake detector places the gap two seconds into each local probe.
    assert!(spans.contains(&(31500000, 50000000)), "{spans:?}");
    assert!(spans.windows(2).all(|w| w[0].1 == w[1].0));
    assert!(
        db.query_row(
            "SELECT start_us<=43000000 AND end_us>43000000 FROM speech_chunks WHERE id=1",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    let trace = std::fs::read_to_string(&log).unwrap();
    assert!(trace.starts_with("vad "), "{trace}");
    assert!(
        trace
            .lines()
            .filter_map(|l| l.strip_prefix("transcribe "))
            .all(|v| v.parse::<i64>().unwrap() <= 28000)
    );
    assert_eq!(run(&["speech", "run"]), result);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), trace);
    // A failed inference retries its persisted input, without a second VAD pass.
    db.execute("UPDATE speech_chunks SET status='failed' WHERE id=1", [])
        .unwrap();
    control("retry-failed");
    assert_eq!(run(&["speech", "run"]), result);
    let repeated = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        repeated.lines().last(),
        trace.lines().find(|line| line.starts_with("transcribe "))
    );
    assert_eq!(repeated.lines().count(), trace.lines().count() + 1);
}
