use super::*;
#[test]
fn upstream_is_explicit_and_bound_to_signed_file() {
    let dir = tempfile::tempdir().unwrap();
    let e = Entry {
        name: "model.int8.onnx".into(),
        size: 239233841,
        packed: 10,
        sha256: "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51".into(),
    };
    assert!(upstream(dir.path(), "speech", &e).is_none());
    assert_eq!(
        upstream(Path::new(github::BASE), "speech", &e).is_some(),
        !github::BASE.is_empty()
    );
    assert!(upstream(Path::new("https://example.org"), "speech", &e).is_none());
    fs::write(dir.path().join("upstream.txt"), "v1").unwrap();
    assert_eq!(upstream(dir.path(), "speech", &e).unwrap().bytes, 163002883);
    assert!(upstream(dir.path(), "media", &e).is_none());
    assert!(
        upstream(
            dir.path(),
            "speech",
            &Entry {
                sha256: "0".repeat(64),
                ..e
            }
        )
        .is_none()
    );
}
