//! Isolation for the disposable Finder-launchable distribution. Never used by stable or automated A/B builds.
use crate::live::{Error, Result};
use std::path::{Component, Path, PathBuf};

pub(crate) const ID: &str = "com.hatecut.manualpreview";

fn unavailable() -> Error {
    Error::new(
        "PREVIEW_ISOLATED",
        "手测预览只能读写自己的项目；不能打开正式版项目。",
    )
}

pub(crate) fn root() -> Result<PathBuf> {
    let path = std::env::home_dir()
        .ok_or_else(unavailable)?
        .join("Library/Application Support")
        .join(ID);
    crate::storage::check(&path)?;
    Ok(path)
}

pub(crate) fn project(path: &Path) -> Result<()> {
    let root = root()?;
    if !path.is_absolute()
        || !path.starts_with(&root)
        || path == root
        || path.components().any(|part| part == Component::ParentDir)
    {
        return Err(unavailable());
    }
    crate::storage::check(path)?;
    #[cfg(unix)]
    if std::fs::metadata(path).is_ok_and(|meta| {
        use std::os::unix::fs::MetadataExt;
        meta.is_file() && meta.nlink() != 1
    }) {
        return Err(unavailable());
    }
    Ok(())
}

pub(crate) fn projects() -> Result<PathBuf> {
    let folder = root()?.join("Projects");
    project(&folder)?;
    std::fs::create_dir_all(&folder)
        .map_err(|error| Error::new("PREVIEW_PROJECTS", error.to_string()))?;
    Ok(folder)
}

pub(crate) fn component_action(op: &str) -> Result<()> {
    if op == "list" {
        Ok(())
    } else {
        Err(Error::new(
            "PREVIEW_COMPONENTS_DISABLED",
            "手测预览仅使用包内音频工具，不安装或借用正式版模型。",
        ))
    }
}
