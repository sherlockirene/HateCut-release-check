use podcast_desktop_lib::live::{self, Draft, Operation, ProjectData, Store};
use std::path::PathBuf;

fn fixture() -> ProjectData {
    serde_json::from_value(serde_json::json!({
        "source": {"start": 0.0, "end": 3.0},
        "groups": [{"id": 0, "start": 0, "label": "测试"}],
        "clips": [
            {"id": "a", "start": 0.0, "end": 1.0, "text": "我也", "group": 0},
            {"id": "b", "start": 1.0, "end": 2.0, "text": "我也", "group": 0},
            {"id": "c", "start": 2.0, "end": 3.0, "text": "另一段", "group": 0}
        ],
        "paragraphStarts": ["a"],
        "initialDraft": {"order": ["a","b","c"], "deleted": [], "moved": [], "placements": {}},
        "marks": [{"id":"repeat", "type":"repeated_start","origin":"agent","anchor":{"scope":"source","ids":["a"]}}]
    })).unwrap()
}

struct TempProject(tempfile::TempDir);

impl TempProject {
    fn new() -> Self {
        Self(
            tempfile::Builder::new()
                .prefix("podcast-live-")
                .tempdir()
                .unwrap(),
        )
    }

    fn path(&self) -> PathBuf {
        self.0.path().join("project.sqlite")
    }
}

fn changes() -> Vec<Operation> {
    vec![
        Operation::Delete {
            ids: vec!["a".into()],
        },
        Operation::Move {
            ids: vec!["c".into()],
            before: Some("b".into()),
        },
    ]
}

#[test]
fn repeated_word_is_edited_by_occurrence_and_moves_keep_original_source() {
    let data = fixture();
    let edited = live::apply_operations(&data, &data.initial_draft, &changes()).unwrap();
    assert_eq!(edited.deleted, ["a"]);
    assert_eq!(edited.order, ["a", "c", "b"]);
    assert_eq!(
        live::spans(&data, &edited).unwrap(),
        [[2.0, 3.0], [1.0, 2.0]]
    );
    assert_eq!(data.clips[0].text, data.clips[1].text);
    assert!(
        live::apply_operations(
            &data,
            &edited,
            &[Operation::Delete {
                ids: vec!["我也".into()]
            }]
        )
        .is_err()
    );
}

#[test]
fn agent_leaves_known_risky_boundaries_for_manual_editing() {
    let mut data = fixture();
    data.clips[0].risk = Some("相邻发音连读".into());
    let location = TempProject::new();
    let store = Store::create(&location.path(), data).unwrap();
    assert_eq!(
        store.submit(0, "删除第一处", changes()).unwrap_err().code,
        "RISK_REVIEW_REQUIRED"
    );
    let snapshot = store.snapshot().unwrap();
    assert!(snapshot.intents.is_empty());
    let mut manual = snapshot.draft;
    manual.deleted.push("a".into());
    assert_eq!(store.commit(0, manual).unwrap().draft.deleted, ["a"]);
}

#[test]
fn pending_intent_is_visible_without_changing_the_edit_and_retry_is_safe() {
    let location = TempProject::new();
    let a = Store::create(&location.path(), fixture()).unwrap();
    let b = Store::open(&location.path()).unwrap();
    let submitted = a.submit(0, "删第一处我也并移动一段", changes()).unwrap();
    let id = submitted.intents[0].id;
    let fresh = b.snapshot().unwrap();
    assert_eq!(fresh.revision, 0);
    assert_eq!(fresh.change, 1);
    assert_eq!(fresh.draft.order, ["a", "b", "c"]);
    assert_eq!(b.apply_intent(id).unwrap_err().code, "INTENT_NOT_APPROVED");
    b.approve(id).unwrap();
    let applied = a.apply_intent(id).unwrap();
    assert_eq!(applied.revision, 1);
    assert_eq!(applied.draft.deleted, ["a"]);
    assert_eq!(b.apply_intent(id).unwrap().revision, 1);
    assert_eq!(b.snapshot().unwrap().draft.order, ["a", "c", "b"]);
}

#[test]
fn competing_writes_and_undo_use_the_current_version() {
    let location = TempProject::new();
    let a = Store::create(&location.path(), fixture()).unwrap();
    let b = Store::open(&location.path()).unwrap();
    let state = a.snapshot().unwrap();
    let mut left: Draft = state.draft.clone();
    left.deleted.push("b".into());
    a.commit(state.revision, left).unwrap();
    let mut right = state.draft;
    right.deleted.push("a".into());
    assert_eq!(
        b.commit(state.revision, right).unwrap_err().code,
        "VERSION_CONFLICT"
    );
    assert_eq!(b.snapshot().unwrap().draft.deleted, ["b"]);
    assert!(b.undo(1).unwrap().draft.deleted.is_empty());
    assert_eq!(a.redo(2).unwrap().draft.deleted, ["b"]);
}

#[test]
fn cli_reads_and_changes_the_same_project_through_real_processes() {
    let location = TempProject::new();
    let store = Store::create(&location.path(), fixture()).unwrap();
    let run = |args: &[&str]| {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .arg("--project")
            .arg(location.path())
            .args(args)
            .output()
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(result.status.success(), value["ok"] == true);
        value
    };
    let matches = run(&["mark", "find", "--preset", "speech_cleanup"]);
    assert_eq!(matches["result"]["matches"][0]["ranges"][0]["id"], "a");
    let path = location.0.path().join("intent.json");
    std::fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({
            "baseRevision": 0, "title": "剪掉第一处并移动一段", "operations": changes()
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(run(&["intent", "submit", "--input", path.to_str().unwrap()])["ok"] == true);
    assert_eq!(
        run(&["edit", "apply", "--intent", "1"])["error"]["code"],
        "INTENT_NOT_APPROVED"
    );
    store.approve(1).unwrap();
    assert_eq!(
        run(&["edit", "apply", "--intent", "1"])["result"]["revision"],
        1
    );
    assert_eq!(store.snapshot().unwrap().draft.order, ["a", "c", "b"]);
    assert_eq!(
        run(&["document", "read"])["result"]["ranges"][0]["deleted"],
        true
    );
}
