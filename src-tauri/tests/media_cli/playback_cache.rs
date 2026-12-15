#[test]
fn shared_track_preview_writes_a_bounded_wav_with_source_offset() {
    let temp = tempfile::tempdir().unwrap();
    let media = temp.path().join("audio.mkv");
    mix_fixture(&media);
    let database = temp.path().join("test.sqlite");
    let db = database.to_str().unwrap();
    assert_eq!(cli(&["--project", db, "project", "create"])["ok"], true);
    assert_eq!(
        cli(&[
            "--project",
            db,
            "asset",
            "add",
            "--input",
            media.to_str().unwrap()
        ])["ok"],
        true
    );
    let wav = temp.path().join("preview.wav");
    let args = [
        "--project",
        db,
        "track",
        "preview",
        "--asset",
        "asset-1",
        "--stream",
        "1",
        "--start-us",
        "50000",
        "--end-us",
        "150000",
        "--output",
        wav.to_str().unwrap(),
    ];
    let result = cli(&args);
    assert_eq!(result["result"]["sampleCount"], 2400, "{result}");
    let data = std::fs::read(&wav).unwrap();
    let mut chunk = 12;
    while &data[chunk..chunk + 4] != b"data" {
        let size = u32::from_le_bytes(data[chunk + 4..chunk + 8].try_into().unwrap()) as usize;
        chunk += 8 + size + (size % 2);
    }
    let samples = &data[chunk + 8..];
    assert_eq!(samples.len(), 9_600);
    // The resampler can leave a small filter transient immediately before the first frame.
    let stereo = samples.as_chunks::<4>().0;
    let onset = stereo
        .iter()
        .enumerate()
        .find(|(_, bytes)| i16::from_le_bytes([bytes[0], bytes[1]]).abs() > 20)
        .unwrap()
        .0;
    assert_eq!(onset, 1200);
    assert_eq!(cli(&args)["error"]["code"], "OUTPUT_EXISTS");
}

#[test]
fn waveform_reports_measured_peaks_with_silence_before_delayed_track() {
    let temp = tempfile::tempdir().unwrap();
    let media = temp.path().join("audio.mkv");
    mix_fixture(&media);
    let database = temp.path().join("test.sqlite");
    let db = database.to_str().unwrap();
    assert_eq!(cli(&["--project", db, "project", "create"])["ok"], true);
    assert_eq!(
        cli(&[
            "--project",
            db,
            "asset",
            "add",
            "--input",
            media.to_str().unwrap()
        ])["ok"],
        true
    );
    let reply = cli(&[
        "--project",
        db,
        "track",
        "waveform",
        "--asset",
        "asset-1",
        "--stream",
        "1",
    ]);
    let peaks = reply["result"]["peaks"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"));
    assert_eq!(peaks.len(), 960);
    assert!(
        peaks[..200]
            .iter()
            .all(|peak| peak.as_f64().unwrap() == 0.0)
    );
    assert!(
        peaks[250..700]
            .iter()
            .any(|peak| peak.as_f64().unwrap() > 0.02)
    );
    assert!(
        peaks[760..]
            .iter()
            .all(|peak| peak.as_f64().unwrap() == 0.0)
    );
}

#[test]
fn prepared_pcm_is_reused_across_processes_and_edit_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    mix_fixture(&source);
    let db = dir.path().join("project.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", db.to_str().unwrap()];
        values.extend_from_slice(args);
        cli(&values)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", source.to_str().unwrap()])["ok"],
        true
    );
    let prepare = || run(&["wave", "prepare", "--asset", "asset-1", "--stream", "0"]);
    let cold = prepare();
    assert_eq!(cold["ok"], true, "{cold}");
    assert_eq!(cold["result"]["sampleCount"], 19200);
    assert_eq!(cold["result"]["cacheHit"], false);
    let cut = run(&[
        "wave",
        "delete",
        "--asset",
        "asset-1",
        "--base-revision",
        "0",
        "--start-us",
        "100000",
        "--end-us",
        "200000",
    ]);
    assert_eq!(cut["ok"], true, "{cut}");
    assert_eq!(prepare()["result"]["cacheHit"], true);
    assert_eq!(run(&["edit", "undo", "--base-revision", "1"])["ok"], true);
    assert_eq!(prepare()["result"]["cacheHit"], true);

    let state = run(&["wave", "read", "--asset", "asset-1"]);
    let cleared = run(&["wave", "clear-cache"]);
    assert_eq!(cleared["result"]["removedBytes"], 153600, "{cleared}");
    assert_eq!(run(&["wave", "read", "--asset", "asset-1"]), state);
    assert_eq!(prepare()["result"]["cacheHit"], false);

    std::fs::rename(&source, dir.path().join("old.mkv")).unwrap();
    mix_fixture(&source);
    assert_eq!(prepare()["result"]["cacheHit"], false);
}

#[test]
fn live_play_rejects_stale_versions_without_opening_an_audio_device() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    mix_fixture(&source);
    let db = dir.path().join("project.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", db.to_str().unwrap()];
        values.extend_from_slice(args);
        cli(&values)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", source.to_str().unwrap()])["ok"],
        true
    );
    assert_eq!(
        run(&[
            "wave",
            "delete",
            "--asset",
            "asset-1",
            "--base-revision",
            "0",
            "--start-us",
            "20000",
            "--end-us",
            "80000"
        ])["ok"],
        true
    );
    let stale = run(&[
        "wave",
        "play",
        "--asset",
        "asset-1",
        "--base-revision",
        "0",
        "--start-us",
        "10000",
        "--end-us",
        "120000",
    ]);
    assert_eq!(stale["error"]["code"], "VERSION_CONFLICT", "{stale}");
    let invalid = run(&[
        "wave",
        "play",
        "--asset",
        "asset-1",
        "--base-revision",
        "1",
        "--start-us",
        "340000",
        "--end-us",
        "350000",
    ]);
    assert_eq!(invalid["error"]["code"], "INVALID_WAVE_RANGE", "{invalid}");
}

#[test]
fn late_preview_reports_sparse_cache_in_edited_coordinates_and_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("seek.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=f=391:r=48000:d=16"
            ])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    let db = dir.path().join("project.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", db.to_str().unwrap()];
        values.extend_from_slice(args);
        let result = cli(&values);
        assert_eq!(result["ok"], true, "{result}");
        result["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", source.to_str().unwrap()]);
    let preview = dir.path().join("end.wav");
    run(&[
        "wave",
        "preview",
        "--asset",
        "asset-1",
        "--base-revision",
        "0",
        "--start-us",
        "13000000",
        "--end-us",
        "13200000",
        "--output",
        preview.to_str().unwrap(),
    ]);
    let coverage = |revision| {
        run(&[
            "wave",
            "cache-read",
            "--asset",
            "asset-1",
            "--base-revision",
            revision,
        ])
    };
    assert_eq!(
        coverage("0")["ready"],
        serde_json::json!([{"start":576000,"end":768000}])
    );
    run(&[
        "wave",
        "delete",
        "--asset",
        "asset-1",
        "--base-revision",
        "0",
        "--start-us",
        "100000",
        "--end-us",
        "300000",
    ]);
    assert_eq!(
        coverage("1")["ready"],
        serde_json::json!([{"start":566400,"end":758400}])
    );
    assert_eq!(run(&["wave", "clear-cache"])["removedBytes"], 1536000);
    assert_eq!(coverage("1")["ready"], serde_json::json!([]));
    let input = dir.path().join("selection.json");
    let input = input.to_str().unwrap();
    std::fs::write(
        input,
        r#"{"words":[{"id":"late","text":"片尾","startUs":13000000,"endUs":13200000}]}"#,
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
        input,
    ]);
    let version = run(&["document", "info"]);
    std::fs::write(
        input,
        serde_json::json!({
            "baseRevision":version["revision"],"baseChange":version["change"],"at":{"quote":"片尾"}
        })
        .to_string(),
    )
    .unwrap();
    let exported = dir.path().join("selection.wav");
    run(&[
        "document",
        "export",
        "--input",
        input,
        "--output",
        exported.to_str().unwrap(),
    ]);
    assert_eq!(
        std::fs::read(exported).unwrap(),
        std::fs::read(preview).unwrap()
    );
    assert_eq!(
        coverage(&version["revision"].to_string())["ready"],
        serde_json::json!([{"start":566400,"end":758400}])
    );
}

#[test]
fn waveform_peak_file_is_reused_after_reopen_and_rebuilt_after_clear() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("peaks.mkv");
    mix_fixture(&source);
    let db = dir.path().join("project.sqlite");
    let run = |args: &[&str]| {
        let mut values = vec!["--project", db.to_str().unwrap()];
        values.extend_from_slice(args);
        let result = cli(&values);
        assert_eq!(result["ok"], true, "{result}");
        result["result"].clone()
    };
    run(&["project", "create"]);
    run(&["asset", "add", "--input", source.to_str().unwrap()]);
    let waveform = || run(&["track", "waveform", "--asset", "asset-1", "--stream", "1"]);
    let expected = waveform();
    let cache = db.with_file_name("project.sqlite.pcm-cache");
    let peak_file = std::fs::read_dir(&cache)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|suffix| suffix == "peaks"))
        .unwrap();
    assert_eq!(waveform(), expected);
    let size = peak_file.metadata().unwrap().len();
    assert_eq!(run(&["wave", "clear-cache"])["removedBytes"], size);
    assert!(!peak_file.exists());
    assert_eq!(waveform(), expected);
    assert!(peak_file.is_file());
}

#[test]
fn playback_series_checks_all_revisions_before_using_the_device() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("series.sqlite");
    let media = dir.path().join("media.mkv");
    mix_fixture(&media);
    let run = |args: &[&str]| {
        let mut all = vec!["--project", db.to_str().unwrap()];
        all.extend_from_slice(args);
        cli(&all)
    };
    assert_eq!(run(&["project", "create"])["ok"], true);
    assert_eq!(
        run(&["asset", "add", "--input", media.to_str().unwrap()])["ok"],
        true
    );
    let input = dir.path().join("series.json");
    let play = || {
        run(&[
            "wave",
            "play-series",
            "--asset",
            "asset-1",
            "--input",
            input.to_str().unwrap(),
        ])
    };
    std::fs::write(&input, "[]").unwrap();
    assert_eq!(play()["error"]["code"], "EMPTY_PLAYBACK_SERIES");
    std::fs::write(
        &input,
        r#"[
      {"revision":0,"startUs":0,"endUs":200000},
      {"revision":1,"startUs":100000,"endUs":300000}
    ]"#,
    )
    .unwrap();
    assert_eq!(play()["error"]["code"], "VERSION_CONFLICT");
    assert!(!db.with_file_name("series.sqlite.pcm-cache").exists());
}

#[test]
fn waveform_waits_for_the_shared_slot_while_project_writes_continue() {
    use std::{
        fs::{self, File},
        time::Duration,
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("audio.mkv");
    mix_fixture(&source);
    let db = dir.path().join("project.sqlite");
    let project = db.to_str().unwrap();
    assert_eq!(
        cli(&["--project", project, "project", "create"])["ok"],
        true
    );
    assert_eq!(
        cli(&[
            "--project",
            project,
            "asset",
            "add",
            "--input",
            source.to_str().unwrap()
        ])["ok"],
        true
    );
    let root = db.with_file_name("project.sqlite.pcm-cache");
    fs::create_dir(&root).unwrap();
    let mutex = File::create(root.join("background-waveform.lock")).unwrap();
    mutex.lock().unwrap();
    let mut waveform = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .args([
            "--project",
            project,
            "track",
            "waveform",
            "--asset",
            "asset-1",
            "--stream",
            "0",
        ])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    assert_eq!(
        cli(&[
            "--project",
            project,
            "wave",
            "delete",
            "--asset",
            "asset-1",
            "--base-revision",
            "0",
            "--start-us",
            "50000",
            "--end-us",
            "60000"
        ])["ok"],
        true
    );
    std::thread::sleep(Duration::from_millis(700));
    let waiting = waveform.try_wait().unwrap().is_none();
    mutex.unlock().unwrap();
    assert!(waveform.wait().unwrap().success());
    assert!(waiting, "cold waveform bypassed the shared slot");
}
