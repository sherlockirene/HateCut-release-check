use serde_json::Value;
use std::{path::Path, process::Command};

fn cli(args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .args(args)
        .output()
        .unwrap();
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.success(), result["ok"] == true, "{result}");
    result
}

fn mix_fixture(path: &Path) {
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.4",
            "-itsoffset",
            "0.1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=660:duration=0.2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:duration=0.4",
            "-map",
            "0:a",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-c:a",
            "pcm_s16le",
            "-metadata:s:a:0",
            "title=合并",
            "-metadata:s:a:1",
            "title=主持人",
            "-metadata:s:a:2",
            "title=嘉宾",
            "-disposition:a:0",
            "0",
            "-disposition:a:1",
            "default",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn read_stereo_frames(path: &Path) -> Vec<i16> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "s16le", "-"])
        .output()
        .unwrap();
    assert!(output.status.success());
    output
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|frame| i16::from_le_bytes([frame[0], frame[1]]))
        .collect()
}
