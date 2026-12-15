// Credentials only apply to the built-in repository, never a user-provided host.
use crate::live::{Error, Result};
use serde_json::Value;
use std::process::Command;
#[cfg(hatecut_internal)]
use std::process::Stdio;
fn source_error() -> Error {
    Error::new(
        "GITHUB_SOURCE",
        "无法读取 GitHub 发布信息，请检查网络后重试。",
    )
}
fn io(_: std::io::Error) -> Error {
    source_error()
}
// Empty constants deliberately carry no destination. Never infer a repository
// from git remotes, PR authors or the environment of a running desktop app.
pub const UPDATE_REPO: &str = env!("HATECUT_CLIENT_REPO");
pub const COMPONENT_REPO: &str = env!("HATECUT_CLIENT_COMPONENTS");
pub const UPDATE_API: &str = concat!(
    "https://api.github.com/repos/",
    env!("HATECUT_CLIENT_REPO"),
    "/releases"
);
pub const UPDATE_DOWNLOAD: &str = concat!(
    "https://github.com/",
    env!("HATECUT_CLIENT_REPO"),
    "/releases/download/"
);
pub const DOWNLOAD: &str = concat!(
    "https://github.com/",
    env!("HATECUT_CLIENT_COMPONENTS"),
    "/releases/download"
);
pub const BASE: &str = if COMPONENT_REPO.is_empty() {
    ""
} else if cfg!(target_arch = "aarch64") {
    concat!(
        "https://github.com/",
        env!("HATECUT_CLIENT_COMPONENTS"),
        "/releases/download/v0.1.8-beta.1"
    )
} else {
    concat!(
        "https://github.com/",
        env!("HATECUT_CLIENT_COMPONENTS"),
        "/releases/download/v0.1.9-beta.1"
    )
};

pub fn component_source(value: &str) -> bool {
    !BASE.is_empty() && value == BASE
}

#[cfg(any(hatecut_internal, test))]
pub(super) fn needs_login(status: u16) -> bool {
    matches!(status, 401 | 403 | 404)
}
#[cfg(hatecut_internal)]
fn denied() -> Error {
    Error::new(
        "COMPONENT_LOGIN",
        "无法匿名访问内测发布。请用 GitHub CLI 执行 gh auth login，确认账号有仓库读取权限后重新检查。",
    )
}
#[cfg(hatecut_internal)]
fn gh(args: &[&str]) -> Result<Vec<u8>> {
    for path in ["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "gh"] {
        if let Ok(out) = Command::new(path)
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            return if out.status.success() {
                Ok(out.stdout)
            } else {
                Err(denied())
            };
        }
    }
    Err(denied())
}
#[cfg(any(hatecut_internal, test))]
fn asset_id(metadata: &[u8], name: &str) -> Result<u64> {
    let release: Value = serde_json::from_slice(metadata).map_err(|_| source_error())?;
    release["assets"]
        .as_array()
        .and_then(|items| items.iter().find(|a| a["name"] == name))
        .and_then(|a| a["id"].as_u64())
        .ok_or_else(|| Error::new("COMPONENT_SOURCE", "当前 GitHub Release 缺少该组件文件。"))
}
pub fn releases() -> Result<Value> {
    if UPDATE_REPO.is_empty() {
        return Err(source_error());
    }
    let output = Command::new("/usr/bin/curl")
        .args([
            "-q",
            "-s",
            "--connect-timeout",
            "5",
            "--max-time",
            "15",
            "--max-filesize",
            "8388608",
            "-w",
            "%{http_code}",
            UPDATE_API,
        ])
        .output()
        .map_err(io)?;
    if !output.status.success() || output.stdout.len() < 3 {
        return Err(source_error());
    }
    let (body, status) = output.stdout.split_at(output.stdout.len() - 3);
    let data = match status {
        b"200" => body.to_vec(),
        #[cfg(hatecut_internal)]
        _ if needs_login(String::from_utf8_lossy(status).parse().unwrap_or(0)) => gh(&[
            "api",
            "--hostname",
            "github.com",
            &format!("repos/{UPDATE_REPO}/releases"),
        ])?,
        _ => return Err(source_error()),
    };
    serde_json::from_slice(&data).map_err(|_| source_error())
}
pub fn resolve(repo: &'static str, tag: &str, name: &str) -> Result<(String, Option<String>)> {
    if repo.is_empty()
        || (repo != UPDATE_REPO && repo != COMPONENT_REPO)
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        || !tag.starts_with('v')
        || matches!(name, "" | "." | "..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(source_error());
    }
    let url = format!("https://github.com/{repo}/releases/download/{tag}/{name}");
    #[cfg(not(hatecut_internal))]
    return Ok((url, None));
    #[cfg(hatecut_internal)]
    resolve_internal(repo, tag, name, url)
}

#[cfg(hatecut_internal)]
fn resolve_internal(
    repo: &str,
    tag: &str,
    name: &str,
    url: String,
) -> Result<(String, Option<String>)> {
    let probe = Command::new("/usr/bin/curl")
        .args([
            "-q",
            "-s",
            "-I",
            "--max-time",
            "10",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            &url,
        ])
        .output()
        .map_err(io)?;
    let code = String::from_utf8_lossy(&probe.stdout).parse().unwrap_or(0);
    if matches!(code, 200 | 301 | 302 | 307 | 308) {
        return Ok((url, None));
    }
    if !needs_login(code) {
        return Err(source_error());
    }

    let data = gh(&[
        "api",
        "--hostname",
        "github.com",
        &format!("repos/{repo}/releases/tags/{tag}"),
    ])?;
    let id = asset_id(&data, name)?;
    let token = String::from_utf8(gh(&["auth", "token", "--hostname", "github.com"])?)
        .map_err(|_| denied())?;
    let token = token.trim();
    if token.is_empty() || token.contains(['\r', '\n']) {
        return Err(denied());
    }
    Ok((
        format!("https://api.github.com/repos/{repo}/releases/assets/{id}"),
        Some(format!("Authorization: Bearer {token}\n")),
    ))
}
#[test]
fn only_use_numeric_id_for_exact_asset() {
    let data=br#"{"assets":[{"name":"speech.json.sig","id":10},{"name":"speech.json","id":12,"url":"https://example.org"}]}"#;
    assert_eq!(asset_id(data, "speech.json").unwrap(), 12);
    assert!(asset_id(data, "speech").is_err());
}

#[test]
fn release_and_components_do_not_share_an_implicit_origin() {
    assert!(!component_source(""));
    if UPDATE_REPO.is_empty() {
        assert!(releases().is_err());
    } else {
        assert_eq!(
            UPDATE_API,
            format!("https://api.github.com/repos/{UPDATE_REPO}/releases")
        );
        #[cfg(not(hatecut_internal))]
        {
            let file = "podcast-update-1.2.3-arm64.zip";
            assert_eq!(
                resolve(UPDATE_REPO, "v1.2.3", file).unwrap(),
                (format!("{UPDATE_DOWNLOAD}v1.2.3/{file}"), None)
            );
        }
    }
    assert!(resolve("", "v1.2.3", "file").is_err());
    assert!(resolve(UPDATE_REPO, "v1.2.3", "../escape").is_err());
    if COMPONENT_REPO.is_empty() {
        assert!(BASE.is_empty());
    } else {
        assert!(BASE.starts_with(&format!(
            "https://github.com/{COMPONENT_REPO}/releases/download/"
        )));
    }
}
