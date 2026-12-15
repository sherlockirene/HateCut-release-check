use crate::live::{Error, Result, Store};
use semver::Version;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const BUNDLE_ID: &str = "com.hatecut.releasecheck";
const ARG: &str = "--hatecut-release-check";
const PROJECT: &str = "acceptance.podedit";
const VERSION_NAME: &str = "HateCut 合成验收版本";

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Discover,
    Update,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    mode: Mode,
    from: String,
    to: String,
}

struct Session {
    root: PathBuf,
    request: Request,
}

fn boundary() -> Error {
    Error::new("RELEASE_CHECK_BOUNDARY", "预览验收仅允许专用临时安装。")
}

fn state() -> Error {
    Error::new("RELEASE_CHECK_STATE", "预览验收的版本状态不符合预期。")
}

fn project_error() -> Error {
    Error::new(
        "RELEASE_CHECK_PROJECT",
        "预览验收工程不完整或与更新前不同。",
    )
}

fn plain_version(input: &str) -> Result<Version> {
    let version = Version::parse(input).map_err(|_| state())?;
    if !version.pre.is_empty() || !version.build.is_empty() {
        return Err(state());
    }
    Ok(version)
}

fn read_json(path: &Path) -> Result<Value> {
    const LIMIT: u64 = 4096;
    let meta = fs::symlink_metadata(path).map_err(|_| boundary())?;
    if !meta.is_file() || !(1..=LIMIT).contains(&meta.len()) {
        return Err(boundary());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| boundary())?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| boundary())?;
    if bytes.len() as u64 != meta.len() {
        return Err(boundary());
    }
    serde_json::from_slice(&bytes).map_err(|_| boundary())
}

impl Session {
    fn open(exe: &Path, id: &str, arg: Option<&str>) -> Result<Self> {
        if id != BUNDLE_ID || arg != Some(ARG) {
            return Err(boundary());
        }
        let bundle = exe.ancestors().nth(3).ok_or_else(boundary)?;
        let root = bundle.parent().ok_or_else(boundary)?;
        if bundle.extension() != Some(OsStr::new("app"))
            || !exe.ends_with("Contents/MacOS/podcast-desktop")
            || !root
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| {
                    name.strip_prefix("hatecut-release-check.")
                        .is_some_and(|suffix| {
                            suffix.len() >= 6 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                        })
                })
            || !fs::symlink_metadata(root)
                .is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o777 == 0o700)
        {
            return Err(boundary());
        }
        crate::storage::check(exe).map_err(|_| boundary())?;
        if !fs::symlink_metadata(exe).is_ok_and(|m| m.is_file()) {
            return Err(boundary());
        }
        let request: Request = serde_json::from_value(read_json(&root.join("request.json"))?)
            .map_err(|_| boundary())?;
        if plain_version(&request.from)? >= plain_version(&request.to)? {
            return Err(state());
        }
        Ok(Self {
            root: root.to_owned(),
            request,
        })
    }

    fn check_discovery(&self, info: &Value, arch: &str) -> Result<()> {
        let updating = self.request.mode == Mode::Update;
        let version = if updating {
            &self.request.to
        } else {
            &self.request.from
        };
        if info["current"] != self.request.from
            || info["arch"] != arch
            || info["channel"] == "disabled"
            || info["available"] != updating
            || info["automatic"] != updating
            || info["version"] != version.as_str()
        {
            return Err(state());
        }
        Ok(())
    }

    fn receipt(&self, name: &str, value: Value) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.root).map_err(|_| boundary())?;
        file.write_all(&serde_json::to_vec(&value)?)
            .and_then(|_| file.as_file().sync_all())
            .map_err(|_| boundary())?;
        file.persist_noclobber(self.root.join(name))
            .map_err(|_| boundary())?;
        Ok(())
    }

    fn seed_project(&self) -> Result<String> {
        let path = self.root.join(PROJECT);
        if path.try_exists().map_err(|_| project_error())? {
            return Err(project_error());
        }
        Store::create_empty(&path)?.snapshot_create(VERSION_NAME)?;
        self.project_fingerprint()
    }

    fn project_fingerprint(&self) -> Result<String> {
        let path = self.root.join(PROJECT);
        crate::storage::check(&path).map_err(|_| project_error())?;
        let store = Store::open(&path)?;
        let versions = serde_json::to_value(store.snapshot_list()?)?;
        let items = versions.as_array().ok_or_else(project_error)?;
        if items.len() != 1 || items[0]["name"] != VERSION_NAME || items[0]["active"] != true {
            return Err(project_error());
        }
        let bytes = serde_json::to_vec(&json!([store.snapshot()?, versions]))?;
        Ok(Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect())
    }

    fn remember_project(&self, arch: &str) -> Result<()> {
        let fingerprint = self.seed_project()?;
        self.receipt(
            "before-install.json",
            json!({
                "ok": true,
                "phase": "verified_before_install",
                "from": self.request.from,
                "to": self.request.to,
                "arch": arch,
                "projectSha256": fingerprint,
            }),
        )
    }

    fn verify_project(&self, arch: &str) -> Result<()> {
        let before = read_json(&self.root.join("before-install.json"))?;
        let fingerprint = self.project_fingerprint()?;
        if before["ok"] != true
            || before["phase"] != "verified_before_install"
            || before["from"] != self.request.from
            || before["to"] != self.request.to
            || before["arch"] != arch
            || before["projectSha256"] != fingerprint
        {
            return Err(project_error());
        }
        Ok(())
    }
}

#[cfg(hatecut_release_check)]
mod native;
#[cfg(hatecut_release_check)]
pub(crate) use native::{Probe, scratch};

#[cfg(test)]
mod tests;
