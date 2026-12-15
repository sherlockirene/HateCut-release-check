//! Exercise the binary's wire format and dispatch order, not just its library calls.
use podcast_desktop_lib::{agent, live::Store};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

struct Case {
    root: tempfile::TempDir,
    project: PathBuf,
}

impl Case {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("示例.podedit");
        let case = Self { root, project };
        case.run(&["project", "create"]);
        case
    }

    fn stdout(&self, args: &[&str], code: i32) -> Vec<u8> {
        let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env("HOME", self.root.path())
            .env("USERPROFILE", self.root.path())
            .env_remove("CODEX_THREAD_ID")
            .current_dir(self.root.path())
            .arg("--project")
            .arg(&self.project)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
        output.stdout
    }

    fn run(&self, args: &[&str]) -> Value {
        let bytes = self.stdout(args, 0);
        let reply: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reply["ok"], true, "{args:?}: {reply}");
        assert_eq!(reply["schemaVersion"], 1);
        reply["result"].clone()
    }

    fn reject(&self, args: &[&str], code: &str, message: &str) {
        let error = json!({"schemaVersion":1, "ok":false, "error":{"code":code,"message":message}});
        assert_eq!(
            String::from_utf8(self.stdout(args, 1)).unwrap(),
            format!("{error}\n"),
            "{args:?}"
        );
    }

    fn seed(&self) {
        let result = Command::new("ffmpeg")
            .current_dir(self.root.path())
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=sample_rate=48000:duration=1",
                "tone.wav",
            ])
            .status()
            .unwrap();
        assert!(result.success());
        self.run(&["asset", "add", "--input", "tone.wav"]);
        fs::write(
            self.root.path().join("words.json"),
            r#"{"words":[
            {"id":"w1","text":"你好","startUs":100000,"endUs":300000},
            {"id":"w2","text":"世界","startUs":400000,"endUs":650000}
        ]}"#,
        )
        .unwrap();
        self.run(&[
            "track",
            "put-document",
            "--asset",
            "asset-1",
            "--stream",
            "0",
            "--input",
            "words.json",
        ]);
    }
}

#[test]
fn project_identity_and_global_flags_precede_dispatch_and_activity() {
    let case = Case::new();
    let other = Case::new();
    let wrong = agent::identity(&other.project).unwrap();
    for (group, action) in [
        ("document", "organize"),
        ("speech", "pause"),
        ("timeline", "document"),
    ] {
        case.reject(
            &[group, action, "--project-id", &wrong, "--brief"],
            "PROJECT_CHANGED",
            "工程身份已变化，停止操作并重新选择。",
        );
    }
    for args in [
        ["speech", "status", "--check"],
        ["document", "read", "--brief"],
    ] {
        case.reject(
            &args,
            "INVALID_ARGUMENT",
            "--check 和 --brief 仅支持 document patch。",
        );
    }
    case.reject(
        &["document", "info", "--project-id", &wrong, "--bogus"],
        "UNKNOWN_FLAG",
        "未知选项 --bogus。",
    );
    let activity = case
        .root
        .path()
        .join(".local/share/podcast-desktop/agent/activity");
    assert!(!activity.exists());
    case.reject(
        &["document", "patch", "--brief"],
        "ARGUMENT_REQUIRED",
        "缺少 --input。",
    );
    let dir = activity.join(agent::identity(&case.project).unwrap());
    let entries = fs::read_dir(dir)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(entries.len(), 1);
    let record: Value = serde_json::from_slice(&fs::read(entries[0].path()).unwrap()).unwrap();
    assert_eq!(record["command"], "document patch");
    assert_eq!(record["status"], "failed");
    assert_eq!(record["errorCode"], "ARGUMENT_REQUIRED");
}

#[test]
fn domain_errors_use_the_same_json_channel_as_success() {
    let case = Case::new();
    for group in ["speech", "document", "outline", "paragraph", "mark"] {
        case.reject(
            &[group, "not-a-command"],
            "UNKNOWN_COMMAND",
            "命令不存在。请查看 --help。",
        );
    }
    case.reject(
        &["speech", "retry", "--asset", "asset-1", "--stream", "-1"],
        "INVALID_ARGUMENT",
        "--stream 需要非负整数。",
    );
    case.reject(
        &["speech", "focus", "--asset", "asset-1", "--stream", "0"],
        "ARGUMENT_REQUIRED",
        "缺少 --start-us。",
    );
    case.reject(
        &["document", "find", "--text", "你好", "--limit", "bad"],
        "INVALID_ARGUMENT",
        "--limit 需要非负整数。",
    );
    fs::write(case.root.path().join("input.json"), "[]").unwrap();
    for (group, command) in [
        ("document", "correct"),
        ("mark", "add"),
        ("outline", "update"),
        ("paragraph", "join"),
    ] {
        case.reject(
            &[group, command, "--input", "input.json"],
            "INVALID_ARGUMENT",
            "整理操作需要一个 JSON 对象。",
        );
    }
    assert_eq!(
        case.stdout(&["--json", "speech", "status"], 0),
        concat!(r#"{"ok":true,"result":[],"schemaVersion":1}"#, "\n").as_bytes()
    );
    assert_eq!(
        case.stdout(&["document", "read"], 0),
        concat!(
            r#"{"ok":true,"result":{"nextOffset":null,"ranges":[],"revision":0,"total":0},"schemaVersion":1}"#,
            "\n"
        ).as_bytes()
    );
}

#[test]
fn timeline_preserves_store_bytes_while_document_read_selects_its_own_view() {
    let case = Case::new();
    case.seed();
    let id = agent::identity(&case.project).unwrap();
    let bytes = Store::open(&case.project)
        .unwrap()
        .timeline_document_json()
        .unwrap();
    let mut expected = br#"{"schemaVersion":1,"ok":true,"result":"#.to_vec();
    expected.extend(bytes);
    expected.extend(b"}\n");
    assert_eq!(
        case.stdout(&["timeline", "document", "--project-id", &id], 0),
        expected
    );
    let read = case.run(&["document", "read"]);
    assert_eq!(read["paragraphs"][0]["text"], "你好世界");
    let legacy = case.run(&[
        "document", "read", "--source", "--offset", "0", "--limit", "1",
    ]);
    assert!(legacy["ranges"].is_array() && legacy.get("paragraphs").is_none());
    let paged = case.run(&["document", "read", "--source", "--max-chars", "2"]);
    assert!(paged["paragraphs"].is_array() && paged.get("ranges").is_none());
}

#[test]
fn organize_replay_returns_the_original_receipt_and_rejects_another_payload() {
    let case = Case::new();
    case.seed();
    let before = case.run(&["document", "info"]);
    let cmd = [
        "document",
        "organize",
        "--input",
        "batch.json",
        "--operation-id",
        "same-edit",
    ];
    let write = |quote: &str| {
        let payload = json!({"baseRevision":before["revision"],"baseChange":before["change"],
            "operations":[{"op":"add_mark","kind":"quote","at":{"quote":quote}}]});
        fs::write(case.root.path().join("batch.json"), payload.to_string()).unwrap();
    };
    write("你好");
    let first = case.run(&cmd);
    let saved = case.stdout(&["timeline", "document"], 0);
    assert_eq!(case.run(&cmd), first);
    assert_eq!(
        case.run(&["timeline", "operation", "--id", "same-edit"]),
        first
    );
    write("世界");
    case.reject(
        &cmd,
        "OPERATION_ID_CONFLICT",
        "这个操作编号已用于另一次编辑。",
    );
    assert_eq!(case.stdout(&["timeline", "document"], 0), saved);
    let doc: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(doc["result"]["marks"].as_array().unwrap().len(), 1);
}
