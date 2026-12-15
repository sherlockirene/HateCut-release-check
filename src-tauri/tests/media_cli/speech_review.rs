#[test]
fn speech_issues_lists_matching_chunks_and_precise_cue_reasons() {
    let location = tempfile::tempdir().unwrap();
    let path = location.path().join("issues.podedit");
    let project = path.to_str().unwrap();
    let media = location.path().join("test.mkv");
    mix_fixture(&media);
    assert_eq!(
        cli(&["--project", project, "project", "create"])["ok"],
        true
    );
    let added = cli(&[
        "--project",
        project,
        "asset",
        "add",
        "--input",
        media.to_str().unwrap(),
    ]);
    let asset = added["result"]["id"].as_str().unwrap();
    assert_eq!(
        cli(&[
            "--project",
            project,
            "speech",
            "enqueue",
            "--asset",
            asset,
            "--stream",
            "0"
        ])["ok"],
        true
    );
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute(
        "UPDATE speech_chunks SET status='review' WHERE asset=?1",
        [asset],
    )
    .unwrap();
    db.execute(
        "INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues,status)
        VALUES (?1,0,100000,300000,'test',?2,'review'),(?1,0,300000,400000,'test',?2,'review'),
        (?1,0,100000,300000,'test','{}','failed')",
        rusqlite::params![
            asset,
            r#"[{"id":"cue","text":"需核对的句子","startUs":120000,"endUs":180000}]"#
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO speech_cue_failures SELECT id,'cue','time_bounds','结束时间越界'
        FROM speech_chunks WHERE source='test' AND start_us=100000 AND status='review'",
        [],
    )
    .unwrap();

    let read = |stage, state, offset| {
        cli(&[
            "--project",
            project,
            "speech",
            "issues",
            "--asset",
            asset,
            "--stream",
            "0",
            "--stage",
            stage,
            "--state",
            state,
            "--offset",
            offset,
            "--limit",
            "1",
        ])
    };
    let page = read("align", "review", "0");
    assert_eq!(page["ok"], true, "{page}");
    assert_eq!(page["result"]["total"], 2);
    assert_eq!(page["result"]["nextOffset"], 1);
    assert_eq!(
        page["result"]["items"][0]["targets"][0]["reason"],
        "结束时间越界"
    );
    assert_eq!(page["result"]["items"][0]["targets"][0]["startUs"], 120_000);
    let last = read("align", "review", "1");
    assert_eq!(last["result"]["items"][0]["startUs"], 300_000);
    assert!(last["result"]["nextOffset"].is_null());
    assert_eq!(read("transcribe", "review", "0")["result"]["total"], 1);
    assert_eq!(read("punctuate", "failed", "0")["result"]["total"], 1);
    assert_eq!(read("punctuate", "review", "0")["result"]["total"], 0);
}

#[test]
fn speech_review_accepts_a_candidate_without_changing_audio_and_rejects_stale_revisions() {
    let fixture = tempfile::tempdir().unwrap();
    let db_path = fixture.path().join("review.podedit");
    let audio = fixture.path().join("original.mkv");
    let input = fixture.path().join("input.json");
    mix_fixture(&audio);
    let project = db_path.to_str().unwrap();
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
    assert_eq!(
        run(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"])["ok"],
        true
    );
    std::fs::write(&input, r#"{"words":[{"id":"current","text":"邻","startUs":10000,"endUs":50000,"characterTimed":true},{"id":"current:speech:1","text":"旧","startUs":60000,"endUs":180000,"characterTimed":true}]}"#).unwrap();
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
    let db = rusqlite::Connection::open(&db_path).unwrap();
    db.execute("UPDATE speech_chunks SET status='review' WHERE id=1", [])
        .unwrap();
    db.execute(
        "INSERT INTO speech_asr_conflicts VALUES(1,'candidate',?1)",
        [r#"{"id":"candidate","text":"正确","startUs":50000,"endUs":190000}"#],
    )
    .unwrap();
    let detail = run(&["speech", "review-detail", "--id", "1", "--cue", "candidate"]);
    assert_eq!(detail["result"]["current"], "旧", "{detail}");
    assert_eq!(detail["result"]["candidate"], "正确");
    let issues = run(&[
        "speech",
        "issues",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--stage",
        "transcribe",
        "--state",
        "review",
    ]);
    let target = &issues["result"]["items"][0]["targets"][0];
    assert_eq!(target["current"], detail["result"]["current"], "{issues}");
    assert_eq!(target["text"], detail["result"]["candidate"]);
    let revision = detail["result"]["revision"].as_u64().unwrap();
    let before = run(&["timeline", "document"]);
    let decide = |base| {
        std::fs::write(&input, serde_json::json!({"chunkId":1,"cueId":"candidate","revision":base,"decision":"accept"}).to_string()).unwrap();
        run(&[
            "speech",
            "resolve-review",
            "--input",
            input.to_str().unwrap(),
        ])
    };
    assert_eq!(decide(revision + 1)["error"]["code"], "VERSION_CONFLICT");
    assert_eq!(decide(revision)["ok"], true);
    let read = run(&[
        "track",
        "read-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
    ]);
    assert_eq!(
        read["result"]["document"]["words"][1]["text"], "正确",
        "{read}"
    );
    assert_eq!(
        read["result"]["document"]["words"][1]["id"],
        "current:speech:1"
    );
    assert_ne!(
        read["result"]["document"]["words"][1]["characterTimed"],
        true
    );
    let played = fixture.path().join("review.wav");
    let preview = run(&[
        "speech",
        "review-audio",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--start-us",
        "50000",
        "--end-us",
        "190000",
        "--output",
        played.to_str().unwrap(),
    ]);
    assert_eq!(preview["ok"], true, "{preview}");
    assert_eq!(&std::fs::read(played).unwrap()[..4], b"RIFF");
    let status = run(&["speech", "status"]);
    assert_eq!(status["result"][0]["reviewed"], 1, "{status}");
    assert_eq!(status["result"][0]["alignment"]["queued"], 1, "{status}");
    let after = run(&["timeline", "document"]);
    assert!(before["result"]["audioRevision"].is_number(), "{before}");
    assert_eq!(
        before["result"]["audioRevision"],
        after["result"]["audioRevision"]
    );
    assert_eq!(
        run(&["speech", "review-detail", "--id", "1", "--cue", "candidate"])["error"]["code"],
        "SPEECH_STALE_REVIEW"
    );
}

#[test]
fn speech_queue_closes_only_corroborated_seam_conflicts_without_editing_the_manuscript() {
    let fixture = tempfile::tempdir().unwrap();
    let project = fixture.path().join("seams.podedit");
    let audio = fixture.path().join("source.mkv");
    let input = fixture.path().join("transcript.json");
    let worker = fixture.path().join("worker.py");
    let config = fixture.path().join("speech.json");
    mix_fixture(&audio);
    std::fs::write(
        &worker,
        r#"
import json, sys
for line in sys.stdin:
    request = json.loads(line)
    assert request["op"] == "transcribe"
    print(json.dumps({"items":[{"text":"我们一起回去了","startMs":20,"endMs":300}]}), flush=True)
"#,
    )
    .unwrap();
    let profile = serde_json::json!({"program":"python3","args":[worker],"model":"seam-review"});
    std::fs::write(
        &config,
        serde_json::json!({"transcribe":profile,"align":profile,"punctuate":profile}).to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", project.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .output()
            .unwrap();
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["ok"], true, "{args:?} {result}");
        result["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", audio.to_str().unwrap()]);
    run(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    std::fs::write(
        &input,
        r#"{"words":[{"id":"whole","text":"我们一起回去了。","startUs":20000,"endUs":300000}]}"#,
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
    let db = rusqlite::Connection::open(&project).unwrap();
    db.execute("UPDATE speech_chunks SET status='review' WHERE id=1", [])
        .unwrap();
    for (id, text) in [("short", "一起回去了"), ("different", "不回去了")] {
        db.execute(
            "INSERT INTO speech_asr_conflicts VALUES(1,?1,?2)",
            rusqlite::params![
                id,
                serde_json::json!({"id":id,"text":text,"startUs":140000,"endUs":300000})
                    .to_string()
            ],
        )
        .unwrap();
    }
    let before = run(&["timeline", "document"]);
    let status = run(&["speech", "run"]);
    assert_eq!(status[0]["transcription"]["review"], 1);
    let issues = run(&[
        "speech",
        "issues",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--stage",
        "transcribe",
        "--state",
        "review",
    ]);
    let remaining = issues["items"][0]["targets"].as_array().unwrap();
    assert_eq!(remaining.len(), 1, "{issues}");
    assert_eq!(remaining[0]["cueId"], "different");
    assert_eq!(run(&["timeline", "document"]), before);
    assert_eq!(run(&["speech", "run"]), status);
    let attempts: i64 = db
        .query_row("SELECT count(*) FROM speech_seam_checks", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(attempts, 1);
    db.execute(
        r#"INSERT INTO speech_chunks(id,asset,stream,start_us,end_us,source,cues,status)
         SELECT 2,asset,stream,start_us,end_us,source,'[{"id":"whole"}]','review' FROM speech_chunks WHERE id=1"#,
        [],
    ).unwrap();
    db.execute(
        "INSERT INTO speech_cue_failures VALUES(2,'whole','time_bounds','test')",
        [],
    )
    .unwrap();
    db.execute(
        r#"INSERT INTO speech_chunks(id,asset,stream,start_us,end_us,source,cues,status)
         SELECT 3,asset,stream,10000,50000,source,'[{"id":"elsewhere"}]','review' FROM speech_chunks WHERE id=1"#,
        [],
    ).unwrap();
    let visible = run(&[
        "speech", "issues", "--asset", "asset-1", "--stream", "0", "--stage", "align", "--state",
        "review",
    ]);
    assert_eq!(visible["total"], 1, "{visible}");
    assert_eq!(visible["items"][0]["id"], 3);
    let repair = run(&[
        "speech",
        "repair-review",
        "--asset",
        "asset-1",
        "--stream",
        "0",
    ]);
    assert_eq!(repair, serde_json::json!({"alignment":0,"seams":1}));
    let status = run(&["speech", "status"]);
    assert_eq!(status[0]["alignment"]["review"], 1, "{status}");
    assert_eq!(status[0]["transcription"]["review"], 1);
    assert_eq!(run(&["timeline", "document"]), before);
    std::fs::write(
        &input,
        r#"{"chunkId":1,"cueId":"different","decision":"keep"}"#,
    )
    .unwrap();
    run(&[
        "speech",
        "resolve-review",
        "--input",
        input.to_str().unwrap(),
    ]);
    let status = run(&["speech", "status"]);
    assert_eq!(status[0]["transcription"]["review"], 0);
    assert_eq!(status[0]["alignment"]["queued"], 1, "{status}");
    assert_eq!(status[0]["punctuation"]["queued"], 1, "{status}");
}

#[test]
fn speech_repairs_verified_gap_without_replacing_existing_words() {
    verify_gap(false);
}

#[test]
fn speech_joins_a_split_word_without_replacing_its_first_character() {
    verify_gap(true);
}

fn verify_gap(rail: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seam.podedit");
    let audio = dir.path().join("source.mkv");
    let input = dir.path().join("input.json");
    let worker = dir.path().join("worker.py");
    let config = dir.path().join("speech.json");
    mix_fixture(&audio);
    std::fs::write(
        &worker,
        r#"
import json,sys
for line in sys.stdin:
    r=json.loads(line)
    if r["op"] == "align":
        items=[dict(text=u,startMs=i*50,endMs=(i+1)*50) for i,u in enumerate(r["units"])]
    elif r["ownedEndMs"] > 200:
        items=[dict(text="铁路" if "rail" in sys.argv else "我们一起回家",startMs=20,endMs=340)]
    else:
        items=[dict(text="回家",startMs=0,endMs=160)]
    print(json.dumps({"items":items}),flush=True)
"#,
    )
    .unwrap();
    let profile = serde_json::json!({"program":"python3","args":[worker,if rail {"rail"} else {"gap"}],"model":"seam-test"});
    std::fs::write(
        &config,
        serde_json::json!({"transcribe":profile,"align":profile}).to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .args(["--project", path.to_str().unwrap()])
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", &config)
            .output()
            .unwrap();
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["ok"], true, "{args:?} {result}");
        result["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", audio.to_str().unwrap()]);
    run(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    std::fs::write(
        &input,
        if rail {
            r#"{"words":[{"id":"speech:0:1","text":"铁。","startUs":20000,"endUs":180000}]}"#
        } else {
            r#"{"words":[{"id":"original","text":"我们一起","startUs":20000,"endUs":180000}]}"#
        },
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
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("UPDATE speech_chunks SET status='review' WHERE id=1", [])
        .unwrap();
    db.execute(
        "INSERT INTO speech_asr_conflicts VALUES(1,'candidate',?1)",
        [if rail {
            r#"{"id":"candidate","text":"路","startUs":170000,"endUs":340000}"#
        } else {
            r#"{"id":"candidate","text":"我们一起回家","startUs":20000,"endUs":340000}"#
        }],
    )
    .unwrap();
    let before = run(&["timeline", "document"]);
    let status = run(&["speech", "run"]);
    assert_eq!(status[0]["transcription"]["review"], 0, "{status}");
    let after = run(&["timeline", "document"]);
    assert_eq!(before["audioRevision"], after["audioRevision"]);
    let read = run(&[
        "track",
        "read-document",
        "--asset",
        "asset-1",
        "--stream",
        "0",
    ]);
    let words = read["document"]["words"].as_array().unwrap();
    assert_eq!(
        words
            .iter()
            .map(|word| word["text"].as_str().unwrap())
            .collect::<String>(),
        if rail { "铁路" } else { "我们一起回家" }
    );
    let feed = run(&[
        "timeline",
        "changes",
        "--after",
        &before["change"].to_string(),
    ]);
    assert_eq!(feed["reset"], false);
    let mut materialized = before["words"].as_array().unwrap().clone();
    for edit in feed["changes"].as_array().unwrap() {
        materialized.retain(|word| !edit["remove"].as_array().unwrap().contains(&word["id"]));
        materialized.extend(edit["words"].as_array().unwrap().iter().cloned());
    }
    materialized.sort_by_key(|word| word["startFrame"].as_u64());
    assert_eq!(serde_json::json!(materialized), after["words"]);
    assert_eq!(words[0]["id"], if rail { "speech:0:1" } else { "original" });
    assert_eq!(words[1]["characterTimed"], true);
    assert_eq!(run(&["speech", "run"]), status);
}
