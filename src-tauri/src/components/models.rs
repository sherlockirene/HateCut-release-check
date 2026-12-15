use super::*;

pub(super) const GROUP: [&str; 4] = ["runtime", "sensevoice", "align", "vad"];
pub(super) const ROWS: [&str; 6] = [
    "runtime",
    "sensevoice",
    "align",
    "vad",
    "punctuate",
    "media",
];
pub(super) const VAD_BASE: &str =
    "https://raw.githubusercontent.com/SYSTRAN/faster-whisper/v1.2.1/faster_whisper/assets";
pub(super) fn package(id: &str) -> &str {
    if GROUP.contains(&id) { "speech" } else { id }
}

// A legacy installation stores all speech files together. New models override
// their own files only. The old directory remains usable by other rows.
pub(super) fn folder(dir: &Path, id: &str) -> Option<PathBuf> {
    current(dir, id).or_else(|| {
        if GROUP.contains(&id) {
            current(dir, "speech")
        } else {
            None
        }
    })
}

pub(super) fn row(dir: &Path, id: &str) -> Value {
    let path = folder(dir, id);
    let manifest = path
        .as_ref()
        .and_then(|d| fs::read(d.join("manifest.json")).ok())
        .and_then(|data| serde_json::from_slice::<Package>(&data).ok());
    let bytes = path.as_ref().map_or(0, |d| {
        names(id)
            .unwrap()
            .iter()
            .map(|name| size(&d.join(name)))
            .sum::<u64>()
    });
    let progress = fs::read(dir.join(format!("{id}.progress")))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    json!({"id":id,"installed":active(id).is_some(),"version":manifest.map(|p|p.version),"bytes":bytes,"progress":progress})
}

pub(super) fn plans(package: &Package, source: &str) -> Value {
    let mut result = json!({});
    for id in ROWS
        .into_iter()
        .filter(|id| self::package(id) == package.id)
    {
        let mut bytes = 0;
        let mut download = 0;
        let mut urls = Vec::new();
        let online = github::component_source(source);
        let mut has_tokens = false;
        for e in package
            .files
            .iter()
            .filter(|e| names(id).unwrap().contains(&e.name.as_str()))
        {
            bytes += e.size;
            if has_tokens && e.name == "tokens.txt" {
                continue;
            }
            let (url, n) = if let Some(u) = upstream(Path::new(source), &package.id, e) {
                has_tokens = online && id == "sensevoice";
                (
                    format!(
                        "https://github.com/k2-fsa/sherpa-onnx/releases/download/{}/{}.tar.bz2",
                        u.folder, u.archive
                    ),
                    u.bytes,
                )
            } else if online && id == "vad" {
                (format!("{VAD_BASE}/silero_vad_v6.onnx"), e.size)
            } else {
                let base = if online && id == "align" {
                    format!("{}/v0.1.8-beta.1", github::DOWNLOAD)
                } else {
                    source.trim_end_matches('/').to_owned()
                };
                (format!("{base}/{}-{}.gz", package.id, e.name), e.packed)
            };
            urls.push(url);
            download += n;
        }
        result[id] = json!({"bytes":bytes,"download":download,"required":bytes+download,"urls":urls,"version":package.version});
    }
    result
}

pub(super) fn retire_legacy_files(dir: &Path, id: &str) -> Result<()> {
    if GROUP.contains(&id)
        && let Some(old) = current(dir, "speech")
    {
        if !fs::symlink_metadata(&old).is_ok_and(|m| m.is_dir()) {
            return Err(invalid());
        }
        for file in names(id)? {
            match fs::remove_file(old.join(file)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io(e)),
            }
        }
        if names("speech")?.iter().all(|n| !old.join(n).exists()) {
            fs::remove_file(pointer(dir, "speech")).map_err(io)?;
            fs::remove_dir_all(old).map_err(io)?;
        }
    }
    Ok(())
}

pub(super) fn remove(dir: &Path, id: &str) -> Result<()> {
    if let Some(old) = current(dir, id) {
        fs::remove_file(pointer(dir, id)).map_err(io)?;
        fs::remove_dir_all(old).map_err(io)?;
    }
    for e in fs::read_dir(dir).map_err(io)?.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&format!("{id}-")) && name.ends_with(".part") {
            fs::remove_file(e.path()).map_err(io)?;
        }
    }
    Ok(())
}
