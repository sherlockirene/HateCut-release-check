use super::*;
use serde_json::{Value, json};
use std::process::Command;

fn fixture() -> (tempfile::TempDir, fs::Metadata) {
    let resources = tempfile::tempdir().unwrap();
    let source = resources.path().join(AUDIO);
    // Generated in the test, not a user recording or a TTS/model dependency.
    let result = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=mono",
            "-t",
            "306",
            "-c:a",
            "flac",
        ])
        .arg(&source)
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    let script: Script = serde_json::from_str(SCRIPT).unwrap();
    let cues = script
        .lines
        .iter()
        .enumerate()
        .map(|(i, cue)| json!({"id":cue.id,"endFrame": (i as u64 + 1) * 9 * wave::RATE}))
        .collect::<Vec<_>>();
    fs::write(
        resources.path().join(TIMING),
        json!({
            "schemaVersion":1,"sampleRate":wave::RATE,"sourceFrames":306 * wave::RATE,"lines":cues
        })
        .to_string(),
    )
    .unwrap();
    (resources, fs::metadata(&source).unwrap())
}

#[test]
fn opens_active_fine_edit_with_original_rough_and_fine_snapshots() {
    let (resources, metadata) = fixture();
    let projects = tempfile::tempdir().unwrap();
    let original_audio = fs::read(resources.path().join(AUDIO)).unwrap();
    let path = create(projects.path(), resources.path()).unwrap();
    assert!(path.starts_with(projects.path()));
    let store = Store::open(&path).unwrap();
    let initial = store.timeline_document().unwrap();
    let rows = words(&store).unwrap();
    assert_eq!(rows.len(), 31);
    assert_eq!(
        &rows[..4]
            .iter()
            .map(|cue| cue.word_id.as_str())
            .collect::<Vec<_>>(),
        &["opening", "greeting", "early-point", "first-question"]
    );
    assert!(rows.iter().any(|cue| cue.heading.is_some()));
    assert_eq!(initial["marks"].as_array().unwrap().len(), 5);
    let traces = initial["editTraces"].as_array().unwrap();
    assert!(traces.iter().any(|trace| trace["kind"] == "move"));
    assert_eq!(
        traces
            .iter()
            .filter(|trace| trace["kind"] == "delete")
            .count(),
        3
    );
    let snapshots = serde_json::to_value(store.snapshot_list().unwrap()).unwrap();
    let snapshots = snapshots.as_array().unwrap();
    assert_eq!(snapshots.len(), 3);
    assert_eq!(snapshots[0]["name"], "03 精剪：去掉重复句");
    assert_eq!(snapshots[0]["active"], true);
    assert_eq!(snapshots[1]["name"], "02 粗剪：删冗余、调开场");
    assert_eq!(snapshots[2]["name"], "01 原始访谈");
    assert_eq!(
        snapshots
            .iter()
            .map(|s| s["durationFrames"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![279 * wave::RATE, 288 * wave::RATE, 306 * wave::RATE]
    );

    let export = |filename: &str| {
        store
            .timeline_render(
                store.snapshot().unwrap().revision,
                None,
                &projects.path().join(filename),
            )
            .unwrap()
    };
    assert_eq!(export("fine.wav"), 279 * wave::RATE);
    for (index, frames) in [(2, 306), (1, 288), (0, 279)] {
        store
            .snapshot_restore(
                snapshots[index]["id"].as_i64().unwrap(),
                store.snapshot().unwrap().revision,
            )
            .unwrap();
        assert_eq!(export(&format!("version-{index}.wav")), frames * wave::RATE);
    }
    assert_eq!(
        fs::read(projects.path().join("fine.wav")).unwrap(),
        fs::read(projects.path().join("version-0.wav")).unwrap()
    );
    let source = store.snapshot().unwrap().assets[0].path.clone();
    assert!(source.starts_with(path.parent().unwrap()));
    assert_eq!(fs::read(&source).unwrap(), original_audio);
    let again = create(projects.path(), resources.path()).unwrap();
    assert_ne!(again.parent(), path.parent());
    assert_eq!(
        fs::read(resources.path().join(AUDIO)).unwrap(),
        original_audio
    );
    assert_eq!(
        metadata.modified().unwrap(),
        fs::metadata(resources.path().join(AUDIO))
            .unwrap()
            .modified()
            .unwrap()
    );
}

#[test]
fn failed_seed_leaves_no_project_or_committed_media_copy() {
    let (resources, _) = fixture();
    let projects = tempfile::tempdir().unwrap();
    let file = resources.path().join(TIMING);
    let mut timing: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    timing["lines"][0]["id"] = json!("not-the-first-line");
    fs::write(file, timing.to_string()).unwrap();
    let error = create(projects.path(), resources.path()).unwrap_err();
    assert_eq!(error.code, "DEMO_ASSET_INVALID");
    assert!(projects.path().read_dir().unwrap().next().is_none());
}

#[test]
fn shipped_mandarin_demo_has_all_cues_and_expected_edit_boundaries() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/intro-demo");
    let projects = tempfile::tempdir().unwrap();
    let path = create(projects.path(), &source).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(words(&store).unwrap().len(), 31);
    let snapshots = serde_json::to_value(store.snapshot_list().unwrap()).unwrap();
    assert_eq!(snapshots[0]["active"], true);
    assert_eq!(
        snapshots
            .as_array()
            .unwrap()
            .iter()
            .map(|snap| snap["durationFrames"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![14_205_196, 14_424_352, 15_156_168],
    );
}
