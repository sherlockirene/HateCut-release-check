use super::*;

const SHA256: &str = "4cbf549b8326f60f80f2536d9eefeb450a9abe83365a098031c89719f1be17d2";

/// Check signed catalogue and real upstream model bytes in CI scratch only.
/// Runtime activation is intentionally not part of the release check.
pub(crate) fn release_check_vad(root: &Path) -> Result<Value> {
    if github::BASE.is_empty() {
        return Err(source_error());
    }
    let scratch = tempfile::tempdir_in(root).map_err(io)?;
    let dir = scratch.path();
    let transfer = Transfer {
        id: "vad",
        dir,
        source: github::BASE,
        done: 0,
        total: 0,
        batch: false,
    };
    let (stage, package) = transfer.prepare_manifest_for("vad")?;
    let entry = package.files.first().ok_or_else(invalid)?;
    if entry.sha256 != SHA256 || entry.packed != entry.size {
        return Err(invalid());
    }
    transfer.fetch_payload("vad", entry, None)?;
    let verified = stage.path().join("vad.onnx");
    copy_verified_vad(&part_path(dir, "vad", entry, None), &verified, entry)?;
    Ok(json!({
        "ok": true,
        "component": "vad",
        "downloaded": true,
        "activated": false,
        "arch": package.arch,
        "version": package.version,
        "bytes": entry.size,
        "sha256": entry.sha256,
    }))
}
