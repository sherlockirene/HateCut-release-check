use super::Store;
use crate::{media::StructureKind, project::render::render_request, timeline, wave};
use std::{collections::HashSet, time::Duration};

fn put_heading(store: &Store, actor: &str, id: &str, title: &str) {
    store
        .write_as(actor, |state, _| {
            let mut draft = state.current.draft.clone();
            draft
                .main_sequence
                .get_or_insert_with(Default::default)
                .structure
                .insert(
                    id.to_owned(),
                    timeline::StructureAnchor {
                        source_frame: 0,
                        summary: None,
                        kind: StructureKind::Heading {
                            level: 1,
                            title: title.to_owned(),
                        },
                    },
                );
            state.apply(draft);
            Ok(true)
        })
        .unwrap();
}

#[test]
fn wal_project_save_refresh_and_playback_open_complete_concurrently() {
    // SQLite 3.51.1 can deadlock in the Unix VFS while another connection
    // opens or closes a WAL file. Use a build with the upstream fix.
    assert!(
        rusqlite::version_number() >= 3_051_003,
        "bundled SQLite {}",
        rusqlite::version()
    );
    let dir = tempfile::tempdir().unwrap();
    let audio = dir.path().join("short.wav");
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=f=400:r=48000:d=0.2"
            ])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    let path = dir.path().join("concurrent.sqlite");
    let store = Store::create_empty(&path).unwrap();
    let asset = store.add_asset(&audio, None).unwrap();
    let frames = wave::source_frames(&asset).unwrap();
    let revision = store.snapshot().unwrap().revision;
    store
        .timeline_compose(
            revision,
            vec![timeline::Clip {
                id: "audio".into(),
                source_id: asset.id,
                source_start_frame: 0,
                source_end_frame: frames,
                stream: None,
            }],
        )
        .unwrap();
    let initial = store.snapshot().unwrap();
    let initial_revision = initial.revision;
    let audio_revision = initial.audio_revision();
    let (done, waited) = std::sync::mpsc::channel();
    let start = std::sync::Arc::new(std::sync::Barrier::new(3));
    for role in ["desktop", "refresh", "playback"] {
        let (path, done, start) = (path.clone(), done.clone(), start.clone());
        std::thread::spawn(move || {
            start.wait();
            for n in 0..80 {
                let store = Store::open(&path).unwrap();
                match role {
                    "desktop" => put_heading(&store, role, "anchor", &format!("标题 {n}")),
                    "refresh" => {
                        store.since(u64::MAX).unwrap();
                        store.timeline_document().unwrap();
                    }
                    _ => {
                        let mut request = render_request(initial_revision, None, None).unwrap();
                        request.audio_revision = Some(audio_revision);
                        let plan = store.timeline_playback_plan(&request).unwrap();
                        assert!(!plan.parts.is_empty());
                        store.playback_cache_view(None, &request).unwrap();
                    }
                }
            }
            done.send(role).unwrap();
        });
    }
    drop(done);
    let completed = (0..3)
        .map(|_| waited.recv_timeout(Duration::from_secs(15)).unwrap())
        .collect::<HashSet<_>>();
    assert_eq!(completed, HashSet::from(["desktop", "refresh", "playback"]));
    let updated = store.snapshot().unwrap();
    assert_eq!(updated.revision, initial_revision + 80);
    assert_eq!(updated.audio_revision(), audio_revision);
    store
        .timeline_desktop_edit(
            updated.revision,
            timeline::EditCommand::DeleteRanges {
                ranges: vec![wave::Range {
                    start: 10,
                    end: 100,
                }],
            },
        )
        .unwrap();
    let mut request = render_request(initial_revision, None, None).unwrap();
    request.audio_revision = Some(audio_revision);
    assert_eq!(
        store.timeline_playback_plan(&request).err().unwrap().code,
        "VERSION_CONFLICT"
    );
    assert_eq!(
        store
            .playback_cache_view(None, &request)
            .err()
            .unwrap()
            .code,
        "VERSION_CONFLICT"
    );
}

#[test]
fn own_undo_after_a_cli_edit_preserves_the_other_heading() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::create_empty(&dir.path().join("history.sqlite")).unwrap();
    put_heading(&store, "desktop", "a", "桌面章节");
    put_heading(&store, "cli", "b", "CLI 章节");
    let undone = store.timeline_desktop_travel(1, false).unwrap();
    let structure = &undone.draft.main_sequence.unwrap().structure;
    assert!(!structure.contains_key("a"));
    assert!(structure.contains_key("b"));
    put_heading(&store, "cli", "c", "另一个 CLI 章节");
    let redone = store.timeline_desktop_travel(3, true).unwrap();
    let structure = &redone.draft.main_sequence.unwrap().structure;
    assert!(structure.contains_key("a") && structure.contains_key("b"));
    assert!(structure.contains_key("c"));
}

#[test]
fn own_undo_rejects_overlapping_heading_changes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::create_empty(&dir.path().join("history.sqlite")).unwrap();
    put_heading(&store, "desktop", "a", "桌面章节");
    put_heading(&store, "cli", "a", "CLI 章节");
    assert_eq!(
        store.timeline_desktop_travel(2, false).unwrap_err().code,
        "UNDO_CONFLICT"
    );
    let reopened = Store::open(&dir.path().join("history.sqlite")).unwrap();
    let snapshot = reopened.snapshot().unwrap();
    assert_eq!(snapshot.revision, 2);
    assert_eq!(snapshot.change, 2);
    assert!(snapshot.can_undo);
    assert!(!snapshot.can_redo);
    assert_eq!(
        snapshot.draft.main_sequence.unwrap().structure["a"].kind,
        StructureKind::Heading {
            level: 1,
            title: "CLI 章节".into()
        },
    );
    assert_eq!(
        reopened.timeline_desktop_travel(2, false).unwrap_err().code,
        "UNDO_CONFLICT"
    );
}

#[test]
fn desktop_mark_undo_preserves_a_later_cli_heading() {
    let dir = tempfile::tempdir().unwrap();
    let audio = dir.path().join("mark.wav");
    assert!(
        std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=mono:d=0.1"
            ])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    let store = Store::create_empty(&dir.path().join("marks.sqlite")).unwrap();
    let asset = store.add_asset(&audio, None).unwrap();
    let document = serde_json::from_str(
        r#"{"words":[{"id":"word","text":"开场","startUs":0,"endUs":50000}]}"#,
    )
    .unwrap();
    store.put_track_document(&asset.id, 0, document).unwrap();
    let target = || timeline::TextTarget {
        clip_id: format!("{}:0", asset.id),
        word_id: "word".to_owned(),
        expected_start_frame: Some(0),
        expected_end_frame: Some(2400),
    };
    store
        .timeline_desktop_edit(
            1,
            timeline::EditCommand::AddMark {
                targets: vec![target()],
                kind: "quote".into(),
                origin: "user".into(),
                note: String::new(),
            },
        )
        .unwrap();
    store
        .timeline_edit(
            1,
            timeline::EditCommand::SetStructure {
                target: target(),
                summary: None,
                structure: StructureKind::Heading {
                    level: 1,
                    title: "CLI 标题".into(),
                },
            },
        )
        .unwrap();
    assert_eq!(store.track_document(&asset.id, 0).unwrap().marks.len(), 1);
    assert_eq!(store.timeline_desktop_travel(1, false).unwrap().revision, 2);
    assert!(store.track_document(&asset.id, 0).unwrap().marks.is_empty());
    assert_eq!(
        store.timeline_document().unwrap()["words"][0]["heading"]["title"],
        "CLI 标题"
    );
    assert_eq!(store.timeline_desktop_travel(2, true).unwrap().revision, 2);
    assert_eq!(store.track_document(&asset.id, 0).unwrap().marks.len(), 1);
}

#[test]
fn existing_marker_only_writes_in_explicit_timing_build() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("isolated.podedit");
    let marker = temp.path().join("isolated.podedit.perf-enabled");
    let log = temp.path().join("isolated.podedit.perf.jsonl");
    let store = Store::create_empty(&path).unwrap();
    store.write(|_| Ok(false)).unwrap();
    assert!(!log.exists());
    std::fs::write(&marker, b"keep").unwrap();
    std::fs::write(&log, b"existing\n").unwrap();
    store.write(|_| Ok(false)).unwrap();
    let text = std::fs::read_to_string(log).unwrap();
    assert_eq!(std::fs::read(marker).unwrap(), b"keep");
    if cfg!(feature = "editor-test-timing") {
        assert!(text.starts_with("existing\n"));
        assert!(text.contains("sqlite_transaction"));
    } else {
        assert_eq!(text, "existing\n");
    }
}
