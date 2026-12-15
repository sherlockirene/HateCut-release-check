//! Exercise the CLI protocol with synthetic audio and deterministic
//! model answers. The worker only records operation, units and input duration.
use serde_json::{Value, json};
use std::{fs, process::Command};

struct Project(tempfile::TempDir);

impl Project {
    fn new(answers: Value) -> Self {
        let root = tempfile::tempdir().unwrap();
        let file = |name: &str| root.path().join(name);
        let audio = file("one-second.wav");
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:sample_rate=48000:duration=1"
                ])
                .arg(&audio)
                .status()
                .unwrap()
                .success()
        );
        fs::write(file("answers.json"), answers.to_string()).unwrap();
        fs::write(
            file("model.py"),
            r#"
import json, sys, wave
from pathlib import Path
root = Path(__file__).parent
answers = json.loads((root / "answers.json").read_text(encoding="utf-8"))
for line in sys.stdin:
    request = json.loads(line)
    key = "".join(request.get("units", [])) or request["op"]
    with wave.open(request["audio"], "rb") as source:
        duration = source.getnframes() * 1000 // source.getframerate()
    with (root / "steps").open("a", encoding="utf-8") as log:
        print(key, duration, file=log)
    window_key = f"{key} {duration}"
    print(json.dumps(answers[window_key if window_key in answers else key]), flush=True)
"#,
        )
        .unwrap();
        let profile = json!({"program":"python3","args":[file("model.py")],"model":"fixture"});
        fs::write(
            file("speech.json"),
            json!({"transcribe":profile,"align":profile}).to_string(),
        )
        .unwrap();
        let project = Project(root);
        project.run(&["project", "create"]);
        project.run(&["asset", "add", "--input", audio.to_str().unwrap()]);
        project
    }

    fn run(&self, args: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .arg("--project")
            .arg(self.0.path().join("case.podedit"))
            .args(args)
            .env("PODCAST_SPEECH_CONFIG", self.0.path().join("speech.json"))
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            output.status.success() && reply["ok"] == true,
            "{args:?}: {reply}"
        );
        reply["result"].clone()
    }

    fn seed(&self, words: Value) {
        let input = self.0.path().join("transcript.json");
        fs::write(&input, json!({"words":words}).to_string()).unwrap();
        self.run(&[
            "track",
            "put-document",
            "--asset",
            "asset-1",
            "--stream",
            "0",
            "--input",
            input.to_str().unwrap(),
        ]);
    }

    fn process(&self) -> Value {
        self.run(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
        let status = self.run(&["speech", "run"]);
        assert_eq!(status[0]["failed"], 0, "{status}");
        self.run(&[
            "track",
            "read-document",
            "--asset",
            "asset-1",
            "--stream",
            "0",
        ])["document"]
            .clone()
    }

    fn steps(&self) -> String {
        fs::read_to_string(self.0.path().join("steps")).unwrap()
    }
}

#[test]
fn speech_transcription_keeps_valid_neighbors_and_clamps_the_first_valid_emotion() {
    let p = Project::new(json!({"transcribe":{
        "items":[
            {"text":"negative","startMs":-1,"endMs":10},
            {"text":"A","startMs":20,"endMs":100},
            {"text":"overlap","startMs":95,"endMs":150},
            {"text":"  ","startMs":150,"endMs":190},
            {"text":"zero","startMs":200,"endMs":200},
            {"text":"B","startMs":110,"endMs":160},
            {"text":"C","startMs":950,"endMs":1100}
        ],
        "annotations":[
            {"kind":"other","value":"sad","startMs":0,"endMs":100},
            {"kind":"emotion","value":"unknown","startMs":0,"endMs":100},
            {"kind":"emotion","value":"angry","startMs":40,"endMs":40},
            {"kind":"emotion","value":"happy","startMs":-1,"endMs":1100},
            {"kind":"emotion","value":"sad","startMs":10,"endMs":150}
        ]
    }}));
    let doc = p.process();
    let words = doc["words"].as_array().unwrap();
    assert_eq!(words.len(), 3);
    for (index, (text, start, end)) in [
        ("A", 20000, 100000),
        ("B", 110000, 160000),
        ("C", 950000, 1000000),
    ]
    .into_iter()
    .enumerate()
    {
        let word = &words[index];
        assert_eq!(word["id"], format!("speech:1:{index}"));
        assert_eq!(word["text"], text);
        assert_eq!(word["startUs"], start);
        assert_eq!(word["endUs"], end);
        assert_ne!(word["characterTimed"], true);
    }
    assert_eq!(
        doc["emotions"],
        json!([{"id":"speech-emotion:1","emotion":"happy","startUs":0,"endUs":1000000,"stream":0,"model":"fixture"}])
    );
    assert_eq!(p.process(), doc);
    assert_eq!(p.steps(), "transcribe 1000\n");
}

#[test]
fn speech_batch_retries_only_mismatched_units_and_keeps_the_first_cue() {
    let p = Project::new(json!({
        "甲乙":{"items":[{"text":"甲","startMs":10,"endMs":60},{"text":"错","startMs":210,"endMs":250}]},
        "乙":{"items":[{"text":"乙","startMs":5,"endMs":75}]}
    }));
    p.seed(json!([
        {"id":"first","text":"甲，","startUs":100000,"endUs":220000},
        {"id":"next","text":"乙。","startUs":300000,"endUs":410000}
    ]));
    let before = p.run(&["timeline", "document"]);
    let doc = p.process();
    assert_eq!(p.steps(), "甲乙 310\n乙 110\n");
    assert_eq!(
        doc["words"],
        json!([
            {"id":"first","text":"甲，","startUs":110000,"endUs":160000,"characterTimed":true},
            {"id":"next","text":"乙。","startUs":305000,"endUs":375000,"characterTimed":true}
        ])
    );
    let after = p.run(&["timeline", "document"]);
    assert!(before["audioRevision"].is_number());
    assert_eq!(after["audioRevision"], before["audioRevision"]);
    // Both refinements are published in one document revision, not an audio edit.
    let mut expected = before["timeline"].clone();
    expected["revision"] = json!(expected["revision"].as_u64().unwrap() + 1);
    assert_eq!(after["timeline"], expected);
}

#[test]
fn speech_mixed_skips_the_shared_window_and_preserves_each_issue() {
    let p = Project::new(json!({
        "你好":{"items":[{"text":"你","startMs":0,"endMs":35},{"text":"好","startMs":35,"endMs":80}]},
        "再见":{"items":[{"text":"错","startMs":0,"endMs":40}]}
    }));
    p.seed(json!([
        {"id":"ok","text":"“你好！”","startUs":100000,"endUs":200000},
        {"id":"mixed","text":"M4","startUs":210000,"endUs":300000},
        {"id":"mismatch","text":"再见","startUs":400000,"endUs":550000}
    ]));
    let doc = p.process();
    assert_eq!(p.steps(), "你好 100\n再见 150\n");
    let words = &doc["words"];
    assert_eq!(words[0]["id"], "ok");
    assert_eq!(words[0]["text"], "“你");
    assert_eq!(words[1]["id"], "ok:speech:1");
    assert_eq!(words[1]["text"], "好！”");
    assert_eq!(words[1]["endUs"], 180000);
    assert_eq!(words[2]["text"], "M4");
    assert_eq!(words[3]["text"], "再见");
    let cues = p.run(&["speech", "cues"]);
    for (id, reason) in [("mixed", "unsupported_text"), ("mismatch", "unit_mismatch")] {
        assert!(
            cues.as_array()
                .unwrap()
                .iter()
                .any(|cue| cue["cueId"] == id && cue["reasonCode"] == reason),
            "{cues}"
        );
    }
}

#[test]
fn speech_negative_start_requires_agreement_from_both_padded_windows() {
    for (drift_ms, accepted) in [(30, true), (31, false)] {
        let p = Project::new(json!({
            "答 200":{"items":[{"text":"答","startMs":-1,"endMs":90}]},
            "答 520":{"items":[{"text":"答","startMs":170,"endMs":250}]},
            "答 1000":{"items":[{"text":"答","startMs":410+drift_ms,"endMs":490+drift_ms}]}
        }));
        let seed = json!({"id":"reply","text":"答","startUs":400000,"endUs":600000});
        p.seed(json!([seed]));
        let doc = p.process();
        assert_eq!(p.steps(), "答 200\n答 520\n答 1000\n");
        if accepted {
            assert_eq!(
                doc["words"],
                json!([
                    {"id":"reply","text":"答","startUs":410000,"endUs":490000,"characterTimed":true}
                ])
            );
        } else {
            assert_eq!(doc["words"], json!([seed]));
            let cues = p.run(&["speech", "cues"]);
            assert_eq!(cues[0]["cueId"], "reply");
            assert_eq!(cues[0]["reasonCode"], "time_bounds");
        }
    }
}

#[test]
fn speech_status_reports_one_snapshot_and_hides_blocked_and_superseded_work() {
    let p = Project::new(json!({}));
    assert_eq!(p.run(&["speech", "status"]), json!([]));
    p.run(&["speech", "pause", "--asset", "asset-1", "--stream", "0"]);
    let db = rusqlite::Connection::open(p.0.path().join("case.podedit")).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO speech_chunks(id,asset,stream,start_us,end_us,source,cues,status,error)
        VALUES
            (1,'asset-1',0,0,200111,'source','[]','done',NULL),
            (2,'asset-1',0,200111,399999,'source','[]','review','text review'),
            (3,'asset-1',0,399999,999999,'source','[]','queued',NULL),
            (4,'asset-1',0,200000,300000,'source','[{"id":"blocked"}]','queued',NULL),
            (5,'asset-1',0,0,100000,'source','[{"id":"visible"}]','running',NULL),
            (6,'asset-1',0,0,800000,'source','null','failed','annotation failed'),
            (7,'asset-1',0,0,180000,'source','{}','review','punctuation review'),
            (8,'asset-1',0,0,1000000,'old','[]','superseded',NULL);
        INSERT INTO speech_priority VALUES(3,2),(4,2),(5,2);
        INSERT INTO speech_review_decisions VALUES(7,'example','confirmed');
        INSERT INTO speech_alignment_activity VALUES
            (5,'[{"startUs":1500,"endUs":98000}]'),
            (4,'[{"startUs":245000,"endUs":295000}]');
    "#,
    )
    .unwrap();
    let status = p.run(&["speech", "status"]);
    let counts = |q, r, d, f, c, v| {
        json!({
            "queued":q,"running":r,"done":d,"failed":f,"cancelled":c,"review":v
        })
    };
    assert_eq!(
        status,
        json!([{
            "assetId":"asset-1","stream":0,"kind":"transcribe",
            "transcribePending":0,"transcribedUs":399999,"transcriptionTotalUs":999999,
            "paused":true,"manualQueued":1,"manualRunning":1,"runningKind":"align",
            "queued":1,"running":1,"done":1,"failed":1,"cancelled":0,"review":2,
            "transcription":counts(1,0,1,0,0,1),"alignment":counts(0,1,0,0,0,0),
            "emotions":counts(0,0,0,1,0,0),"punctuation":counts(0,0,0,0,0,1),
            "reviewed":1,"error":"annotation failed",
            "issue":{"stage":"annotate","startUs":0,"endUs":800000},
            "aligning":[{"startUs":1500,"endUs":98000}]
        }])
    );
    assert_eq!(
        p.run(&["document", "info"])["transcription"],
        json!([{
            "assetId":"asset-1","stream":0,"processedMs":399,"totalMs":999,
            "paused":true,"failed":0,"review":1
        }])
    );
}

#[test]
fn speech_status_legacy_optional_tables_stay_absent_until_a_write() {
    let p = Project::new(json!({}));
    p.run(&["speech", "pause", "--asset", "asset-1", "--stream", "0"]);
    let db = rusqlite::Connection::open(p.0.path().join("case.podedit")).unwrap();
    db.execute_batch(
        "
        DROP TABLE speech_pauses;
        DROP TRIGGER speech_reset_priority;
        DROP TABLE speech_priority;
        DROP TABLE speech_review_decisions;
        DROP TABLE speech_alignment_activity;
        INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues,status)
        VALUES ('asset-1',0,0,100000,'source','[]','queued');
    ",
    )
    .unwrap();
    let status = p.run(&["speech", "status"]);
    let job = &status[0];
    assert_eq!(job["paused"], false);
    assert_eq!(job["transcribePending"], 1);
    for key in ["manualQueued", "manualRunning", "reviewed"] {
        assert_eq!(job[key], 0);
    }
    for key in ["runningKind", "issue", "aligning"] {
        assert!(job.get(key).is_none());
    }
    assert!(job["error"].is_null());
    assert_eq!(
        p.run(&["document", "info"])["transcription"],
        json!([{
            "assetId":"asset-1","stream":0,"processedMs":0,"totalMs":100,
            "paused":false,"failed":0,"review":0
        }])
    );
    let optional: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name IN ('speech_pauses','speech_priority','speech_review_decisions','speech_alignment_activity')",
        [], |row| row.get(0),
    ).unwrap();
    assert_eq!(optional, 0, "a status read must not migrate the project");
}

#[test]
fn speech_queue_control_preserves_pending_attempt_and_unrelated_terminal_rows() {
    let p = Project::new(json!({}));
    let coarse = json!({"id":"selected","text":"你好","startUs":500000,"endUs":700000});
    p.seed(json!([coarse]));
    let command = |op: &str, extra: &[&str]| {
        let mut args = vec!["speech", op, "--asset", "asset-1", "--stream", "0"];
        args.extend_from_slice(extra);
        p.run(&args)
    };
    command("enqueue", &[]);
    let db = rusqlite::Connection::open(p.0.path().join("case.podedit")).unwrap();
    let source: String = db
        .query_row("SELECT source FROM speech_chunks LIMIT 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    db.execute_batch("DELETE FROM speech_chunks; DELETE FROM speech_asr_windows;")
        .unwrap();
    db.execute(
        "INSERT INTO speech_chunks(id,asset,stream,start_us,end_us,source,cues,status,error)
        VALUES (11,'asset-1',0,500000,700000,?1,?2,'running',NULL),
               (12,'asset-1',0,0,400000,?1,'null','failed','keep until retry'),
               (13,'asset-1',0,0,100000,?1,'{}','review','keep for review'),
               (14,'asset-1',0,100000,200000,?1,'[]','done',NULL)",
        rusqlite::params![source, json!([coarse]).to_string()],
    )
    .unwrap();
    db.execute_batch("INSERT INTO speech_priority VALUES(11,1),(12,2);")
        .unwrap();
    let state = || {
        let mut query=db.prepare("SELECT id,status,error,priority FROM speech_chunks c LEFT JOIN speech_priority p ON p.chunk=c.id ORDER BY c.id").unwrap();
        query
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    let before = p.run(&["timeline", "document"]);
    let paused = command("pause", &[]);
    assert_eq!(paused[0]["running"], 1);
    assert_eq!(paused[0]["paused"], true);
    command("retry", &["--cue", "selected"]);
    command("retry", &["--cue", "selected"]);
    assert_eq!(state()[0], (11, "running".into(), None, Some(2)));
    assert_eq!(state().len(), 4);
    let cancelled = command("cancel", &[]);
    assert_eq!(cancelled[0]["paused"], true);
    assert_eq!(cancelled[0]["cancelled"], 1);
    assert_eq!(state()[0], (11, "cancelled".into(), None, Some(2)));
    let resumed = command("resume", &[]);
    assert_eq!(resumed[0]["paused"], false);
    assert_eq!(
        state(),
        vec![
            (11, "queued".into(), None, None),
            (
                12,
                "failed".into(),
                Some("keep until retry".into()),
                Some(2)
            ),
            (13, "review".into(), Some("keep for review".into()), None),
            (14, "done".into(), None, None)
        ]
    );
    command("retry-failed", &[]);
    assert_eq!(state()[1], (12, "queued".into(), None, None));
    assert_eq!(
        state()[2],
        (13, "review".into(), Some("keep for review".into()), None)
    );
    assert_eq!(p.run(&["timeline", "document"]), before);
}

#[test]
fn speech_runner_takes_focus_before_an_earlier_unfocused_window() {
    let p = Project::new(json!({"transcribe":{"items":[]}}));
    p.run(&["speech", "enqueue", "--asset", "asset-1", "--stream", "0"]);
    let db = rusqlite::Connection::open(p.0.path().join("case.podedit")).unwrap();
    db.execute_batch(
        "
        DELETE FROM speech_asr_windows;
        UPDATE speech_chunks SET end_us=200000;
        INSERT INTO speech_chunks(asset,stream,start_us,end_us,source,cues)
        SELECT asset,stream,500000,800000,source,'[]' FROM speech_chunks;
    ",
    )
    .unwrap();
    p.run(&[
        "speech",
        "focus",
        "--asset",
        "asset-1",
        "--stream",
        "0",
        "--start-us",
        "550000",
    ]);
    let done = p.run(&["speech", "run"]);
    assert_eq!(done[0]["done"], 2);
    assert_eq!(p.steps(), "transcribe 300\ntranscribe 200\n");
}
