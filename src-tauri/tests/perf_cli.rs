use serde_json::Value;
use std::process::Command;

fn reject(args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .current_dir(dir.path())
        .args(args)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    let payload: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["schemaVersion"], 1);
    assert!(!String::from_utf8_lossy(&result.stdout).contains("private-sample"));
    assert!(!String::from_utf8_lossy(&result.stderr).contains("private-sample"));
    payload["error"]["code"].as_str().unwrap().to_owned()
}

#[test]
fn perf_never_routes_to_live_or_a_mutable_project_command() {
    for flags in [
        vec!["--project", "private-sample.podedit"],
        vec!["--live"],
        vec!["--compare-asr-threads"],
        vec!["--profile-ort"],
        vec!["--timeline"],
        vec!["--compare-pipeline"],
        vec!["--compare-pipeline-seek"],
        vec!["--pipeline-matrix", "244"],
        vec!["--keep-warm"],
        vec!["--apply"],
        vec!["--output", "private-sample.json"],
        vec!["--backend", "python"],
        vec!["--stream", "1", "--stream", "0"],
    ] {
        let mut args = vec![
            "perf",
            "speech",
            "--input",
            "private-sample.mkv",
            "--backend",
            "onnx",
            "--compare-prefetch",
        ];
        args.extend(flags);
        assert_eq!(reject(&args), "INVALID_ARGUMENT");
    }
    assert_eq!(
        reject(&[
            "project",
            "create",
            "--project",
            "private-sample.podedit",
            "--pairs",
            "1"
        ]),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        reject(&[
            "perf",
            "speech",
            "--input",
            "private-sample",
            "--backend",
            "python",
            "--compare-prefetch"
        ]),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn standard_cli_never_accepts_a_runtime_worker_path() {
    let args = [
        "perf",
        "speech",
        "--input",
        "private-sample",
        "--backend",
        "onnx",
        "--compare-asr-threads",
    ];
    let mut injected = args.to_vec();
    injected.extend(["--worker", "private-sample"]);
    assert_eq!(reject(&injected), "UNKNOWN_FLAG");
    if option_env!("PODCAST_DIAG_ASR_PROGRAM").is_none() {
        assert_eq!(reject(&args), "PERF_ASR_DIAGNOSTIC");
        let mut ort = args;
        *ort.last_mut().unwrap() = "--profile-ort";
        assert_eq!(reject(&ort), "PERF_ASR_DIAGNOSTIC");
    }
}

#[test]
fn rejects_missing_media_and_excess_trials_without_any_project() {
    let mut args = vec![
        "perf",
        "speech",
        "--backend",
        "onnx",
        "--compare-prefetch",
        "--input",
        "private-sample-does-not-exist",
    ];
    for mode in [
        "--compare-pipeline",
        "--compare-pipeline-seek",
        "--compare-prefetch",
    ] {
        args[4] = mode;
        assert_eq!(reject(&args), "PERF_INPUT");
    }
    args.extend(["--pairs", "5"]);
    assert_eq!(reject(&args), "PERF_ARGUMENT");
}

#[test]
fn timeline_uses_one_isolated_pair_and_no_custom_project() {
    let mut args = vec![
        "perf",
        "speech",
        "--input",
        "private-sample-does-not-exist",
        "--backend",
        "onnx",
        "--timeline",
    ];
    assert_eq!(reject(&args), "PERF_INPUT");
    args.extend(["--pairs", "2"]);
    assert_eq!(reject(&args), "PERF_ARGUMENT");
    args.extend(["--project", "private-sample.podedit"]);
    assert_eq!(reject(&args), "INVALID_ARGUMENT");
}

#[test]
fn pipeline_matrix_rejects_arbitrary_threads_mutable_commands_and_normal_builds() {
    let base = [
        "perf",
        "speech",
        "--input",
        "private-sample",
        "--backend",
        "onnx",
        "--pipeline-matrix",
    ];
    for spec in ["241", "266", "144x", "244,", "16", "344j", "144,244;true"] {
        assert_eq!(reject(&[&base[..], &[spec]].concat()), "PERF_ARGUMENT");
    }
    for extra in [
        vec!["--pairs", "2"],
        vec!["--project", "private-sample"],
        vec!["--live"],
        vec!["--compare-pipeline"],
    ] {
        assert_eq!(
            reject(&[&base[..], &["144"], &extra].concat()),
            "INVALID_ARGUMENT"
        );
    }
    if option_env!("PODCAST_DIAG_FA").is_none() {
        assert_eq!(
            reject(&[&base[..], &["144,242j"]].concat()),
            "PERF_ASR_DIAGNOSTIC"
        );
    }
}

#[test]
fn arm_presets_cannot_override_inputs_stream_backend_or_output() {
    for flag in ["--quick", "--matrix"] {
        for extra in [
            vec!["--live"],
            vec!["--check"],
            vec!["--stream", "1"],
            vec!["--output", "x"],
            vec!["--pairs", "4"],
            vec!["--backend", "onnx"],
        ] {
            let mut args = vec!["perf", "speech", flag, "--input", "private-sample"];
            args.extend(extra);
            assert_eq!(reject(&args), "INVALID_ARGUMENT");
        }
        if cfg!(debug_assertions) || option_env!("PODCAST_ARM_MATRIX_SHA256").is_none() {
            assert_eq!(reject(&["perf", "speech", flag, "--check"]), "PERF_PRESET");
        }
    }
    assert_eq!(
        reject(&[
            "perf",
            "speech",
            "--quick",
            "--matrix",
            "--input",
            "private-sample"
        ]),
        "INVALID_ARGUMENT"
    );
}
