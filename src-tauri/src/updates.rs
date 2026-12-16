use crate::github;
use crate::live::{Error, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
};
use tauri::Manager;
use tauri_plugin_updater::UpdaterExt;

// Offline verification needs a syntactically valid URL for restore_update.
// This URL is never fetched. Real downloads use the configured channel only.
const ROOT: &str = "https://updates.invalid";
const OSS: &str = env!("HATECUT_CLIENT_OSS");
pub(crate) fn public_key() -> String {
    let key = env!("HATECUT_CLIENT_KEY");
    if !key.is_empty() {
        return key.to_owned();
    }
    let config: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    config["plugins"]["updater"]["pubkey"]
        .as_str()
        .unwrap()
        .into()
}
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};

fn invalid() -> Error {
    Error::new("UPDATE_INVALID", "更新信息不完整或与当前电脑不匹配。")
}
fn network() -> Error {
    Error::new("UPDATE_NETWORK", "无法获取更新，请检查网络连接后重试。")
}
fn signature_error() -> Error {
    Error::new("UPDATE_SIGNATURE", "更新包签名或版本不匹配，已停止安装。")
}

fn root(input: Option<&str>) -> Result<String> {
    if let Some(value) = input {
        if cfg!(debug_assertions)
            && value
                .strip_prefix("http://127.0.0.1:")
                .is_some_and(|port| port.parse::<u16>().is_ok_and(|p| p > 0))
        {
            return Ok(value.to_owned());
        }
        return Err(Error::new("UPDATE_SOURCE", "仅调试版允许指定回环测试源。"));
    }
    if OSS.is_empty() {
        return Err(Error::new("UPDATE_SOURCE", "此构建未配置 OSS 更新源。"));
    }
    Ok(OSS.to_owned())
}

fn fetch(
    url: &str,
    auth: Option<String>,
    max: usize,
    mut progress: impl FnMut(u8),
) -> Result<Vec<u8>> {
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.arg("-q");
    if auth.is_some() {
        cmd.args([
            "--header",
            "@-",
            "--header",
            "Accept: application/octet-stream",
        ])
        .stdin(Stdio::piped());
    }
    if url.starts_with(github::UPDATE_DOWNLOAD) || auth.is_some() {
        cmd.args(["--location", "--max-redirs", "5", "--proto-redir", "=https"]);
    }
    let mut child = cmd
        .args([
            "-fsS",
            "--connect-timeout",
            "5",
            "--max-time",
            if max <= 1048576 { "12" } else { "180" },
            "--max-filesize",
            &max.to_string(),
            url,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| network())?;
    if auth.is_some_and(|header| {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(header.as_bytes())
            .is_err()
    }) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(network());
    }
    let mut out = child.stdout.take().unwrap();
    let mut bytes = Vec::new();
    let mut buf = [0; 65536];
    let mut last = 0;
    loop {
        match out.read(&mut buf) {
            Ok(0) => break,
            Ok(n) if bytes.len() + n <= max => {
                bytes.extend_from_slice(&buf[..n]);
                let pct = (100 * bytes.len() / max) as u8;
                if pct > last {
                    progress(pct);
                    last = pct;
                }
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(network());
            }
        }
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return Err(network());
    }
    Ok(bytes)
}

struct Release {
    info: Value,
    package: Option<Value>,
}

fn parse(data: &Value, root: &str) -> Result<Release> {
    let version = data["version"].as_str().ok_or_else(invalid)?;
    let v = Version::parse(version).map_err(|_| invalid())?;
    if data["arch"] != ARCH || !v.pre.is_empty() || !v.build.is_empty() {
        return Err(invalid());
    }
    let available = v > Version::parse(CURRENT).unwrap();
    let mut info = json!({"available":available,"version":version,"current":CURRENT,"arch":ARCH,"automatic":false,"changes":[]});
    if !available {
        return Ok(Release {
            info,
            package: None,
        });
    }
    let prefix = format!("{root}/v{version}/{ARCH}/");
    let mac = &data["mac"];
    let manual = mac["url"].as_str().ok_or_else(invalid)?;
    let parsed = tauri::Url::parse(manual).map_err(|_| invalid())?;
    if !parsed.as_str().starts_with(&prefix)
        || !parsed.path().ends_with(".dmg")
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(invalid());
    }
    if let Some(changes) = data["changelog"].as_array() {
        info["changes"] = json!(
            changes
                .iter()
                .filter_map(Value::as_str)
                .take(8)
                .map(|s| s.chars().take(220).collect::<String>())
                .collect::<Vec<_>>()
        );
    }
    info["bytes"] = mac["bytes"].clone();
    let package = if let Some(update) = mac.get("updater") {
        let size = update["bytes"]
            .as_u64()
            .filter(|n| (1..=268435456).contains(n))
            .ok_or_else(invalid)?;
        let url = format!("{prefix}{ARCH}.app.tar.gz");
        if update["url"] != url || !update["signature"].is_string() {
            return Err(invalid());
        }
        info["bytes"] = json!(size);
        info["automatic"] = json!(true);
        Some(json!({"version":version,"url":url,"signature":update["signature"]}))
    } else {
        None
    };
    Ok(Release { info, package })
}

fn lookup(input: Option<&str>) -> Result<Release> {
    if input.is_none() && github::UPDATE_REPO.is_empty() {
        return Ok(Release {
            info: json!({"channel":"disabled","current":CURRENT,"arch":ARCH,"available":false,
                        "automatic":false,"version":CURRENT,"changes":[]}),
            package: None,
        });
    }
    let use_oss =
        cfg!(hatecut_internal) && std::env::var("PODCAST_UPDATE_SOURCE").as_deref() == Ok("oss");
    if input.is_none() && !use_oss {
        let items = github::releases().map_err(|e| {
            if e.code == "COMPONENT_LOGIN" {
                Error::new("UPDATE_LOGIN", e.message)
            } else {
                network()
            }
        })?;
        return github_release(&items, cfg!(hatecut_internal));
    }
    let base = root(input)?;
    let bytes = fetch(
        &format!("{base}/metadata-{ARCH}.json"),
        None,
        1048576,
        |_| {},
    )?;
    parse(
        &serde_json::from_slice(&bytes).map_err(|_| invalid())?,
        &base,
    )
}

fn decoded(text: &str) -> Result<String> {
    String::from_utf8(
        STANDARD
            .decode(text.trim())
            .map_err(|_| signature_error())?,
    )
    .map_err(|_| signature_error())
}

fn verify(bytes: &[u8], package: &Value, key: &str) -> Result<()> {
    let public = PublicKey::decode(&decoded(key)?).map_err(|_| signature_error())?;
    let sig = Signature::decode(&decoded(
        package["signature"].as_str().ok_or_else(invalid)?,
    )?)
    .map_err(|_| signature_error())?;
    public
        .verify(bytes, &sig, false)
        .map_err(|_| signature_error())?;
    let fields = sig.trusted_comment().split('\t').collect::<Vec<_>>();
    let version = package["version"].as_str().ok_or_else(invalid)?;
    if !fields.contains(&format!("version:{version}").as_str())
        || !fields.contains(&format!("file:{ARCH}.app.tar.gz").as_str())
    {
        return Err(signature_error());
    }
    Ok(())
}

fn github_release(items: &Value, include_beta: bool) -> Result<Release> {
    let current = Version::parse(CURRENT).unwrap();
    let mut best = None;
    for item in items.as_array().ok_or_else(invalid)? {
        if item["draft"] != false || (!include_beta && item["prerelease"] == true) {
            continue;
        }
        let Some(tag) = item["tag_name"].as_str() else {
            continue;
        };
        let Some(mut v) = tag.strip_prefix('v').and_then(|s| Version::parse(s).ok()) else {
            continue;
        };
        if !v.build.is_empty()
            || (!include_beta && !v.pre.is_empty())
            || (!v.pre.is_empty()
                && !v
                    .pre
                    .as_str()
                    .strip_prefix("beta.")
                    .is_some_and(|n| n.parse::<u32>().is_ok()))
        {
            continue;
        }
        let order = v.clone();
        v.pre = semver::Prerelease::EMPTY;
        if v <= current || best.as_ref().is_some_and(|(prior, _)| prior >= &order) {
            continue;
        }
        let name = format!("podcast-update-{v}-{ARCH}.zip");
        let Some(asset) = item["assets"]
            .as_array()
            .and_then(|a| a.iter().find(|a| a["name"] == name))
        else {
            continue;
        };
        let size = asset["size"]
            .as_u64()
            .filter(|n| (1..=268435456).contains(n))
            .ok_or_else(invalid)?;
        let changes: Vec<_> = item["body"]
            .as_str()
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.strip_prefix("- "))
            .take(8)
            .map(|l| l.chars().take(220).collect::<String>())
            .collect();
        let version = v.to_string();
        best = Some((
            order,
            Release {
                info: json!({"current":CURRENT,"arch":ARCH,"available":true,"automatic":true,"version":version,"bytes":size,"changes":changes}),
                package: Some(json!({"tag":tag,"name":name,"version":version})),
            },
        ));
    }
    Ok(best.map(|(_,r)|r).unwrap_or_else(||Release{info:json!({"current":CURRENT,"arch":ARCH,"available":false,"automatic":false,"version":CURRENT,"changes":[]}),package:None}))
}

fn unpack(zip: &[u8], version: &str, key: &str) -> Result<(Value, Vec<u8>)> {
    let dir = tempfile::tempdir().map_err(|_| invalid())?;
    let path = dir.path().join("update.zip");
    std::fs::write(&path, zip).map_err(|_| invalid())?;
    // Never extract archive paths, permissions or symlinks.
    for (suffix, max) in [(".sig", 8192), ("", 268435456)] {
        let name = format!("{ARCH}.app.tar.gz{suffix}");
        let mut child = Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&path)
            .arg(format!("update-{ARCH}/{name}"))
            .env_remove("UNZIP")
            .env_remove("UNZIPOPT")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| invalid())?;
        let mut file = std::fs::File::create(dir.path().join(&name)).map_err(|_| invalid())?;
        let copied = std::io::copy(&mut child.stdout.take().unwrap().take(max + 1), &mut file);
        if !child.wait().is_ok_and(|s| s.success()) || !copied.is_ok_and(|n| n > 0 && n <= max) {
            return Err(invalid());
        }
    }
    let (_, raw, bytes) = imported(dir.path(), key)?;
    if raw["version"] != version {
        return Err(signature_error());
    }
    Ok((raw, bytes))
}

fn download(release: &Release, progress: impl FnMut(u8)) -> Result<(Value, Vec<u8>)> {
    let package = release.package.as_ref().ok_or_else(invalid)?;
    let size = release.info["bytes"].as_u64().ok_or_else(invalid)? as usize;
    let (url, auth) = if let Some(tag) = package["tag"].as_str() {
        github::resolve(
            github::UPDATE_REPO,
            tag,
            package["name"].as_str().ok_or_else(invalid)?,
        )?
    } else {
        (
            package["url"].as_str().ok_or_else(invalid)?.to_owned(),
            None,
        )
    };
    let bytes = fetch(&url, auth, size, progress)?;
    if bytes.len() != size {
        return Err(signature_error());
    }
    if package["tag"].is_string() {
        let (mut raw, verified) = unpack(
            &bytes,
            package["version"].as_str().ok_or_else(invalid)?,
            &public_key(),
        )?;
        // Restore the canonical release URL, never an API redirect or a credential.
        raw["url"] = json!(format!(
            "{}{}/{}",
            github::UPDATE_DOWNLOAD,
            package["tag"].as_str().ok_or_else(invalid)?,
            package["name"].as_str().ok_or_else(invalid)?
        ));
        return Ok((raw, verified));
    }
    verify(&bytes, package, &public_key())?;
    Ok((package.clone(), bytes))
}

pub fn cli(input: Option<&str>, output: Option<&str>) -> Result<Value> {
    let release = lookup(input)?;
    if let Some(path) = output {
        let (_, bytes) = download(&release, |_| {})?;
        let io = |_| Error::new("UPDATE_OUTPUT", "无法写入更新包，请选择不存在的文件路径。");
        let parent = Path::new(path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(io)?;
        tmp.write_all(&bytes).map_err(io)?;
        tmp.persist_noclobber(path).map_err(|e| io(e.error))?;
    }
    Ok(release.info)
}

fn local_file(path: &Path, max: u64) -> Result<Vec<u8>> {
    let error = || {
        Error::new(
            "UPDATE_LOCAL",
            "请选择解压后的更新目录，需包含当前架构的 .app.tar.gz 和 .sig 文件。",
        )
    };
    let meta = std::fs::symlink_metadata(path).map_err(|_| error())?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max {
        return Err(error());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| error())?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| error())?;
    if bytes.len() as u64 != meta.len() {
        return Err(error());
    }
    Ok(bytes)
}

fn imported(dir: &Path, key: &str) -> Result<(Value, Value, Vec<u8>)> {
    let name = format!("{ARCH}.app.tar.gz");
    let sig = String::from_utf8(local_file(&dir.join(format!("{name}.sig")), 8192)?)
        .map_err(|_| signature_error())?;
    let signature = Signature::decode(&decoded(&sig)?).map_err(|_| signature_error())?;
    let comment = signature.trusted_comment();
    let version = comment
        .split('\t')
        .find_map(|part| part.strip_prefix("version:"))
        .ok_or_else(signature_error)?;
    let v = Version::parse(version).map_err(|_| signature_error())?;
    if !v.pre.is_empty() || !v.build.is_empty() {
        return Err(signature_error());
    }
    let bytes = local_file(&dir.join(&name), 268435456)?;
    // restore_update requires a URL. Installation consumes only the verified bytes.
    let raw = json!({"version":version,"signature":sig.trim(),"url":format!("{ROOT}/v{version}/{ARCH}/{name}")});
    verify(&bytes, &raw, key)?;
    let info = json!({"version":version,"current":CURRENT,"arch":ARCH,"bytes":bytes.len(),"available":v>Version::parse(CURRENT).unwrap(),"automatic":false,"changes":[]});
    Ok((info, raw, bytes))
}

pub fn verify_directory(path: &str) -> Result<Value> {
    if cfg!(hatecut_manual_preview) {
        return Err(invalid());
    }
    Ok(imported(Path::new(path), &public_key())?.0)
}

#[derive(Default)]
pub struct Pending(Mutex<Option<(Value, Vec<u8>)>>);

fn local() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("PODCAST_UPDATE_TEST_ROOT").ok()
    } else {
        None
    }
}

#[tauri::command]
pub async fn update_check() -> Result<Value> {
    tauri::async_runtime::spawn_blocking(|| cli(local().as_deref(), None))
        .await
        .map_err(|_| network())?
}

#[tauri::command]
pub async fn update_download(
    app: tauri::AppHandle,
    version: String,
    progress: tauri::ipc::Channel<u8>,
) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let release = lookup(local().as_deref())?;
        if release.info["version"] != version || release.info["available"] != true {
            return Err(invalid());
        }
        let verified = download(&release, |n| {
            let _ = progress.send(n);
        })?;
        *app.state::<Pending>().0.lock().unwrap() = Some(verified);
        Ok(())
    })
    .await
    .map_err(|_| network())?
}

#[tauri::command]
pub async fn update_install(app: tauri::AppHandle, version: String) -> Result<()> {
    if cfg!(hatecut_manual_preview) {
        return Err(invalid());
    }
    let install_error = || {
        Error::new(
            "UPDATE_INSTALL",
            "安装失败。请将应用移至「应用程序」，或手动下载安装包。",
        )
    };
    let exe = std::env::current_exe().map_err(|_| install_error())?;
    if !cfg!(target_os = "macos")
        || !exe.parent().is_some_and(|p| p.ends_with("Contents/MacOS"))
        || !exe
            .ancestors()
            .nth(3)
            .is_some_and(|p| p.extension().is_some_and(|ext| ext == "app"))
    {
        return Err(install_error());
    }
    let (raw, bytes) = app
        .state::<Pending>()
        .0
        .lock()
        .unwrap()
        .take()
        .ok_or_else(invalid)?;
    if raw["version"] != version {
        return Err(invalid());
    }
    let endpoint = raw["url"]
        .as_str()
        .ok_or_else(invalid)?
        .parse()
        .map_err(|_| invalid())?;
    let update = app
        .updater_builder()
        .endpoints(vec![endpoint])
        .map_err(|_| invalid())?
        .build()
        .map_err(|_| invalid())?
        .restore_update(raw)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(|_| install_error())?
        .map_err(|_| install_error())?;
    app.restart()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_releases_and_rejects_wrong_urls() {
        for v in [CURRENT, "0.0.1"] {
            assert_eq!(
                parse(&json!({"version":v,"arch":ARCH}), ROOT).unwrap().info["available"],
                false
            );
        }
        let mut data = json!({"version":"9.0.0","arch":ARCH,"mac":{"url":format!("{ROOT}/v9.0.0/{ARCH}/Test.dmg")}});
        assert_eq!(parse(&data, ROOT).unwrap().info["automatic"], false);
        data["mac"]["updater"] =
            json!({"bytes":5,"signature":"bad","url":"https://example.org/archive"});
        assert!(parse(&data, ROOT).is_err());
        data["mac"]["updater"]["url"] = json!(format!("{ROOT}/v9.0.0/{ARCH}/{ARCH}.app.tar.gz"));
        assert_eq!(parse(&data, ROOT).unwrap().info["automatic"], true);
        data["arch"] = json!("other");
        assert!(parse(&data, ROOT).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn signed_install_only_replaces_the_temporary_bundle() {
        use std::fs;
        use tauri::test::{mock_builder, mock_context, noop_assets};
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let run = |args: &[&str]| {
            let status = Command::new("pnpm")
                .current_dir(env!("CARGO_MANIFEST_DIR").to_owned() + "/..")
                .args(["tauri", "signer"])
                .args(args)
                .env_remove("TAURI_SIGNING_PRIVATE_KEY")
                .env("TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "")
                .stdout(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
        };
        let key = dir.join("test.key");
        run(&["generate", "--ci", "-w", key.to_str().unwrap()]);
        let pubkey = fs::read_to_string(dir.join("test.key.pub")).unwrap();
        let file = dir.join(format!("{ARCH}.app.tar.gz"));
        // A rebrand changes the archive root, not the installed application path.
        let bundle = format!("{}.app", crate::product_name());
        let binary = "Contents/MacOS/podcast-desktop";
        let staged = dir.join("staged");
        let new_exe = staged.join(&bundle).join(binary);
        fs::create_dir_all(new_exe.parent().unwrap()).unwrap();
        fs::write(&new_exe, b"new").unwrap();
        assert!(
            Command::new("/usr/bin/tar")
                .current_dir(&staged)
                .env("COPYFILE_DISABLE", "1")
                .arg("-czf")
                .arg(&file)
                .arg(&bundle)
                .status()
                .unwrap()
                .success()
        );
        let exe = dir.join("文字剪辑.app").join(binary);
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"old").unwrap();
        run(&[
            "sign",
            "-f",
            key.to_str().unwrap(),
            "--app-version",
            "9.0.0",
            file.to_str().unwrap(),
        ]);
        let sig = fs::read_to_string(dir.join(format!("{ARCH}.app.tar.gz.sig"))).unwrap();
        let bytes = fs::read(&file).unwrap();
        let (info, _, body) = imported(dir, &pubkey).unwrap();
        assert_eq!(info["available"], true);
        assert_eq!(body, bytes);
        fs::write(&file, b"broken").unwrap();
        assert!(imported(dir, &pubkey).is_err());
        fs::write(&file, &bytes).unwrap();
        let mut raw = json!({"version":"9.0.0","signature":sig.trim(),"url":format!("{ROOT}/v9.0.0/{ARCH}/{ARCH}.app.tar.gz")});
        verify(&bytes, &raw, &pubkey).unwrap();
        assert!(verify(&bytes, &raw, &public_key()).is_err());
        raw["version"] = json!("9.0.1");
        assert!(verify(&bytes, &raw, &pubkey).is_err());
        raw["version"] = json!("9.0.0");
        let folder = format!("update-{ARCH}");
        fs::create_dir(dir.join(&folder)).unwrap();
        for suffix in ["", ".sig"] {
            let name = format!("{ARCH}.app.tar.gz{suffix}");
            fs::copy(dir.join(&name), dir.join(&folder).join(&name)).unwrap();
        }
        assert!(
            Command::new("/usr/bin/zip")
                .current_dir(dir)
                .args(["-qr", "test.zip", &folder])
                .status()
                .unwrap()
                .success()
        );
        let zip = fs::read(dir.join("test.zip")).unwrap();
        assert_eq!(unpack(&zip, "9.0.0", &pubkey).unwrap().1, bytes);
        assert!(unpack(&zip, "9.0.1", &pubkey).is_err());
        assert!(unpack(b"broken", "9.0.0", &pubkey).is_err());
        let mut context = mock_context(noop_assets());
        context.config_mut().plugins.0.insert(
            "updater".into(),
            json!({"pubkey":pubkey.trim(),"requireSignedVersion":true}),
        );
        let app = mock_builder()
            .plugin(
                tauri_plugin_updater::Builder::new()
                    .pubkey(pubkey.trim())
                    .build(),
            )
            .build(context)
            .unwrap();
        let update = app
            .updater_builder()
            .endpoints(vec![ROOT.parse().unwrap()])
            .unwrap()
            .executable_path(&exe)
            .build()
            .unwrap()
            .restore_update(raw)
            .unwrap()
            .unwrap();
        assert!(update.install(b"corrupt").is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        update.install(bytes).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        if bundle != "文字剪辑.app" {
            assert!(!dir.join(bundle).exists());
        }
    }
}

#[test]
fn selects_newest_matching_published_update() {
    let item = |tag: &str, arch: &str, draft: bool| json!({"draft":draft,"tag_name":format!("v{tag}"),"assets":[{"name":format!("podcast-update-{}-{arch}.zip",tag.split('-').next().unwrap()),"size":234}]});
    let items = json!([
        item("9.0.1", ARCH, true),
        item("9.0.0", "other", false),
        item("2.0.0-beta.1", ARCH, false),
        item("1.0.0", ARCH, false)
    ]);
    let r = github_release(&items, true).unwrap();
    let public = github_release(&items, false).unwrap();
    assert_eq!(public.info["version"], "1.0.0");
    assert_eq!(
        public.package.unwrap()["name"],
        format!("podcast-update-1.0.0-{ARCH}.zip")
    );
    let mut prerelease = item("3.0.0", ARCH, false);
    prerelease["prerelease"] = json!(true);
    assert_eq!(
        github_release(&json!([prerelease]), false).unwrap().info["available"],
        false
    );
    assert_eq!(r.info["version"], "2.0.0");
    assert_eq!(r.info["automatic"], true);
    assert_eq!(
        github_release(&json!([item(CURRENT, ARCH, false)]), false)
            .unwrap()
            .info["available"],
        false
    );
}
