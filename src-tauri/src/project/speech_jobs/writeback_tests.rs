//! Characterize the last boundary before a model result becomes visible.
use super::{stage::with_alignment_activity, *};
use std::{cell::RefCell, process::Command};

#[test]
fn speech_writeback_rechecks_the_live_job_and_only_notifies_after_commit() {
    let root = tempfile::tempdir().unwrap();
    let audio = root.path().join("tone.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=sample_rate=48000:duration=1"
            ])
            .arg(&audio)
            .status()
            .unwrap()
            .success()
    );
    let store = Store::create_empty(&root.path().join("test.podedit")).unwrap();
    let asset = store.add_asset(&audio, Some(0)).unwrap();
    let cue = Word {
        id: "cue".into(),
        text: "你".into(),
        start_us: 200_000,
        end_us: 400_000,
        character_timed: false,
    };
    let replacement = Word {
        start_us: 250_000,
        end_us: 350_000,
        character_timed: true,
        ..cue.clone()
    };
    store
        .put_track_document(
            &asset.id,
            0,
            TrackDocument {
                words: vec![cue.clone()],
                emotions: vec![],
                marks: vec![],
                outline: vec![],
                structure: vec![],
            },
        )
        .unwrap();
    let db = store.connect(false).unwrap();
    initialize(&db).unwrap();
    let chunk = Chunk {
        id: 11,
        asset: asset.id.clone(),
        stream: 0,
        start: 200_000,
        end: 400_000,
        source: source_key(&asset).unwrap(),
        cues: Cues(vec![cue.clone()]),
    };
    db.execute(
        "INSERT INTO speech_chunks(id,asset,stream,start_us,end_us,source,cues,status) VALUES(11,?1,0,200000,400000,?2,?3,'running')",
        params![asset.id,chunk.source,serde_json::to_string(&chunk.cues).unwrap()]
    ).unwrap();
    let draft = || pipeline::AlignmentDraft {
        pending: vec![cue.clone()],
        replacements: vec![(cue.clone(), vec![replacement.clone()])],
        joined: vec![],
        issues: Default::default(),
        alignment_error: None,
        review: false,
        mixed_transcript: false,
        origin: 0,
    };
    let receipts = RefCell::new(Vec::new());
    let emit = |event| match event {
        SpeechEvent::AlignmentSaved { change, revision } => {
            let fresh = Store::open(&store.0).unwrap();
            assert_eq!(
                fresh.track_document(&asset.id, 0).unwrap().words,
                vec![replacement.clone()]
            );
            let snap = fresh.snapshot().unwrap();
            assert_eq!((change, revision), (snap.change, snap.revision));
            receipts.borrow_mut().push((change, revision));
        }
        _ => panic!("unexpected event when publishing a ready draft"),
    };
    let before = store.timeline_document_json().unwrap();
    store.speech_cancel(&asset.id, 0).unwrap();
    assert!(
        !store
            .commit_alignment(&chunk, "fixture", draft(), &[], &emit)
            .unwrap()
    );
    assert!(receipts.borrow().is_empty());
    assert_eq!(store.timeline_document_json().unwrap(), before);
    let state = || {
        db.query_row("SELECT status FROM speech_chunks WHERE id=11", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
    };
    assert_eq!(state(), "cancelled");
    store.speech_resume(&asset.id, 0).unwrap();
    assert_eq!(state(), "queued");
    db.execute("UPDATE speech_chunks SET status='running' WHERE id=11", [])
        .unwrap();
    assert!(
        store
            .commit_alignment(&chunk, "fixture", draft(), &[], &emit)
            .unwrap()
    );
    assert_eq!(state(), "done");
    assert_eq!(receipts.borrow().len(), 1);
    let after = store.timeline_document_json().unwrap();
    assert!(
        !store
            .commit_alignment(&chunk, "fixture", draft(), &[], &emit)
            .unwrap()
    );
    assert_eq!(store.timeline_document_json().unwrap(), after);
    assert_eq!(receipts.borrow().len(), 1);
}

#[test]
fn speech_alignment_activity_surrounds_worker_and_clears_failed_probes() {
    let db = Connection::open_in_memory().unwrap();
    initialize(&db).unwrap();
    let chunk = Chunk {
        id: 1,
        asset: "example".into(),
        stream: 0,
        start: 0,
        end: 200_000,
        source: "synthetic".into(),
        cues: Cues(Vec::new()),
    };
    let intervals = [AlignmentInterval {
        start_us: 44_000,
        end_us: 98_000,
    }];
    let activity = || {
        db.query_row(
            "SELECT intervals FROM speech_alignment_activity WHERE chunk=1",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .unwrap()
    };
    let events = RefCell::new(Vec::new());
    let result: Result<()> = with_alignment_activity(
        &db,
        &chunk,
        &intervals,
        &|event| {
            assert!(
                activity().is_some(),
                "worker activity remains until after its final notification"
            );
            events
                .borrow_mut()
                .push(serde_json::to_value(event).unwrap());
        },
        || {
            assert_eq!(events.borrow()[0]["phase"], "alignStarted");
            assert_eq!(
                activity().as_deref(),
                Some(r#"[{"startUs":44000,"endUs":98000}]"#)
            );
            Err(Error::new(
                "TEST_BACKEND",
                "fixture model returned no result",
            ))
        },
    );
    assert_eq!(result.unwrap_err().code, "TEST_BACKEND");
    assert_eq!(events.borrow().len(), 2);
    assert_eq!(events.borrow()[1]["phase"], "alignFinished");
    assert_eq!(events.borrow()[1]["success"], false);
    assert!(activity().is_none());
}
