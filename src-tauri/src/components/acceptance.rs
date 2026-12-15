//! macOS only. This module is not compiled into the CLI or application.
use super::*;
use std::io::BufRead;
use std::sync::OnceLock;

static TEST_KEY: OnceLock<Vec<u8>> = OnceLock::new();

pub(super) fn fixture_or(production: &'static [u8]) -> &'static [u8] {
    TEST_KEY.get().map_or(production, Vec::as_slice)
}

// Include the active pointer, signed metadata and every installed file. Staging
// files are not active components and may legitimately remain for resumption.
fn snapshot(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for id in ["runtime", "sensevoice", "align", "vad", "punctuate"] {
        let path = current(dir, id).unwrap();
        verified_package(id, &path, TEST_KEY.get().unwrap()).unwrap();
        assert!(verify_installed(id, &path).is_err());
        let pointer = pointer(dir, id);
        files.push((pointer.clone(), digest(&pointer).unwrap()));
        for item in fs::read_dir(path).unwrap() {
            let file = item.unwrap().path();
            files.push((file.clone(), digest(&file).unwrap()));
        }
    }
    files.sort();
    files
}

#[test]
fn loopback_setup_and_failures_preserve_the_active_install() {
    use std::env;
    const NAME: &str =
        "components::acceptance::loopback_setup_and_failures_preserve_the_active_install";
    const CHILD: &str = "HATECUT_COMPONENT_TEST_CHILD";
    // HOME must change before the component service is initialized. Do not
    // share process globals or the temporary key with any other unit test.
    if env::var_os(CHILD).is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        fs::write(dir.join("empty-home"), NAME).unwrap();
        let ok = Command::new(env::current_exe().unwrap().canonicalize().unwrap())
            .args(["--exact", NAME, "--nocapture"])
            .env_clear()
            .env("HOME", &dir)
            .env("TMPDIR", &dir)
            .env(CHILD, &dir)
            .env("NO_PROXY", "127.0.0.1")
            .env("PATH", env::var_os("PATH").unwrap())
            .status()
            .unwrap();
        assert!(ok.success() && dir.join("done").is_file());
        return;
    }

    let home = PathBuf::from(env::var_os(CHILD).unwrap());
    assert_eq!(env::home_dir().unwrap(), home);
    assert_eq!(fs::read_to_string(home.join("empty-home")).unwrap(), NAME);
    let dir = root().unwrap();
    assert!(dir.starts_with(&home) && !dir.exists());
    let mut server = Command::new("node")
        .arg("../scripts/native-speech/test/fixtures.mjs")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let header = std::io::BufReader::new(server.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    let fixture: Value = serde_json::from_str(&header).unwrap();
    let port = u16::try_from(fixture["port"].as_u64().unwrap()).unwrap();
    let request = |op: &str, id: &str, variant: &str| {
        action(op, id, Some(&format!("http://127.0.0.1:{port}/{variant}")))
    };
    // Default trust must reject the same bytes before any test override.
    assert_eq!(
        request("inspect", "speech", "good").unwrap_err().code,
        "COMPONENT_INVALID"
    );
    TEST_KEY
        .set(fixture["pem"].as_str().unwrap().as_bytes().to_vec())
        .unwrap();
    let catalog = request("catalog", "", "good").unwrap();
    assert!(catalog["models"][0]["available"]["bytes"].as_u64().unwrap() > 0);
    let result = request("setup", "", "good").unwrap();
    assert_eq!(
        result["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["installed"] == true)
            .count(),
        5
    );
    let original = snapshot(&dir);
    for variant in ["wrong-arch", "bad-signature", "changed", "failed-load"] {
        let err = request("update", "speech", variant).unwrap_err();
        assert_eq!(err.code, "COMPONENT_INVALID", "{variant}");
        assert_eq!(snapshot(&dir), original, "{variant}");
    }
    let result = request("update", "speech", "upgrade").unwrap();
    assert_eq!(result["models"][0]["version"], "1.0.1");
    let latest = current(&dir, "speech").unwrap();
    verified_package("speech", &latest, TEST_KEY.get().unwrap()).unwrap();
    assert_eq!(
        request("update", "speech", "good").unwrap_err().code,
        "COMPONENT_DOWNGRADE"
    );
    assert_eq!(current(&dir, "speech").unwrap(), latest);
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
    fs::write(home.join("done"), "ok").unwrap();
}
