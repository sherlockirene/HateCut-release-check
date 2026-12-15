use std::process::Command;

#[test]
fn update_check_rejects_external_override() {
    let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .args(["update", "check", "--input", "https://example.org/index"])
        .output()
        .unwrap();
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["error"]["code"], "UPDATE_SOURCE");
}

#[cfg(debug_assertions)]
#[test]
fn loopback_check_and_reject_bad_download() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let prefix = format!("{root}/v9.0.0/{arch}");
    let data=serde_json::json!({"arch":arch,"version":"9.0.0","changelog":["test"],"mac":{
        "url":format!("{prefix}/test.dmg"),"updater":{"url":format!("{prefix}/{arch}.app.tar.gz"),"bytes":3,"signature":"bad"}
    }}).to_string();
    std::thread::spawn(move || {
        for (body, path) in [
            (&data[..], format!("/metadata-{arch}.json")),
            (&data[..], format!("/metadata-{arch}.json")),
            ("bad", format!("/v9.0.0/{arch}/{arch}.app.tar.gz")),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0; 2048];
            let n = stream.read(&mut buffer).unwrap();
            assert!(String::from_utf8_lossy(&buffer[..n]).starts_with(&format!("GET {path} ")));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
    });
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .arg("update")
            .args(args)
            .args(["--input", &root])
            .env("NO_PROXY", "127.0.0.1")
            .output()
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let info = run(&["check"]);
    assert_eq!(info["result"]["available"], true, "{info}");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.tar.gz");
    assert_eq!(
        run(&["download", "--output", file.to_str().unwrap()])["error"]["code"],
        "UPDATE_SIGNATURE"
    );
    assert!(!file.exists());
}
#[test]
fn missing_private_release_is_not_an_update() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
        .args(["update", "verify", "--input"])
        .arg(dir.path())
        .output()
        .unwrap();
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["error"]["code"], "UPDATE_LOCAL");
    assert!(!out.status.success());
}

#[test]
fn ordinary_build_ignores_runtime_repository_and_channel() {
    if !env!("HATECUT_CLIENT_REPO").is_empty() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    for source in ["oss", "github"] {
        let out = Command::new(env!("CARGO_BIN_EXE_podcastctl"))
            .env_clear()
            .env("HOME", home.path())
            .env("GITHUB_REPOSITORY", "example/must-not-contact")
            .env("HATECUT_RELEASE_CHANNEL", "internal")
            .env("PODCAST_UPDATE_SOURCE", source)
            .args(["update", "check"])
            .output()
            .unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(out.status.success());
        assert_eq!(reply["result"]["channel"], "disabled");
        assert_eq!(reply["result"]["available"], false);
    }
}
