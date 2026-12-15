// A preview is a one-use capability. The renderer sends keys back, never paths.
use super::*;
use serde::Serialize;
use std::{
    fs::File,
    hash::{BuildHasher, RandomState},
    sync::Mutex,
    time::{Duration, Instant},
};

pub(super) fn stale() -> Error {
    Error::new(
        "STORAGE_CHANGED",
        "清单已过期或文件状态已变化，请重新检查。",
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub path: PathBuf,
    pub len: u64,
    #[cfg(unix)]
    id: (u64, u64, i64, i64, u64),
    modified: std::time::SystemTime,
}

impl Stamp {
    pub fn new(path: &Path) -> Result<Self> {
        let m = fs::symlink_metadata(path).map_err(failed)?;
        if !m.is_file() && !m.is_dir() {
            return Err(unsafe_path());
        }
        Ok(Self {
            path: path.to_owned(),
            len: m.len(),
            #[cfg(unix)]
            id: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec(), m.nlink()),
            modified: m.modified().map_err(failed)?,
        })
    }
    pub fn ordinary(path: &Path) -> Result<Self> {
        let m = fs::symlink_metadata(path).map_err(failed)?;
        if !m.is_file() {
            return Err(unsafe_path());
        }
        #[cfg(unix)]
        if m.nlink() != 1 {
            return Err(unsafe_path());
        }
        Self::new(path)
    }
    pub fn verify(&self) -> Result<()> {
        check(&self.path)?;
        if Self::new(&self.path)? != *self {
            return Err(stale());
        }
        Ok(())
    }
    pub fn unlink(&self) -> Result<()> {
        self.verify()?;
        self.unlink_at(false)
    }
    // Resolve each parent without following links, then operate relative to
    // the pinned directory. A swapped ancestor cannot redirect an unlink.
    #[cfg(target_os = "macos")]
    fn unlink_at(&self, directory: bool) -> Result<()> {
        use rustix::fs::{AtFlags, Mode, OFlags, open, openat, statat, unlinkat};
        use std::path::Component;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut dir = open("/", flags, Mode::empty()).map_err(|_| stale())?;
        for part in self.path.parent().ok_or_else(stale)?.components() {
            match part {
                Component::RootDir => {}
                Component::Normal(name) => {
                    dir = openat(&dir, name, flags, Mode::empty()).map_err(|_| stale())?
                }
                _ => return Err(unsafe_path()),
            }
        }
        let name = self.path.file_name().ok_or_else(stale)?;
        let meta = statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| stale())?;
        if meta.st_dev as u64 != self.id.0
            || meta.st_ino as u64 != self.id.1
            || (!directory && meta.st_nlink != 1)
        {
            return Err(stale());
        }
        unlinkat(
            &dir,
            name,
            if directory {
                AtFlags::REMOVEDIR
            } else {
                AtFlags::empty()
            },
        )
        .map_err(|err| failed(err.into()))
    }
    #[cfg(not(target_os = "macos"))]
    fn unlink_at(&self, _: bool) -> Result<()> {
        Err(unsafe_path())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Target {
    Locked,
    Disk(String, Stamp),
    Downloads(Vec<Stamp>),
    Optional {
        name: String,
        dir: Stamp,
        files: Vec<Stamp>,
    },
    Project {
        database: Stamp,
        sources: Vec<Stamp>,
        guard: Stamp,
        files: Vec<Stamp>,
    },
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub id: String,
    pub name: String,
    pub note: String,
    pub group: &'static str,
    pub paths: Vec<PathBuf>,
    pub bytes: u64,
    #[serde(skip)]
    pub target: Target,
}
impl Row {
    pub fn info(id: &str, name: &str, note: &str, paths: Vec<PathBuf>, bytes: u64) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            note: note.into(),
            paths,
            bytes,
            group: "locked",
            target: Target::Locked,
        }
    }
    pub fn offer(mut self, target: Target) -> Self {
        self.group = if matches!(target, Target::Optional { .. }) {
            "optional"
        } else {
            "clear"
        };
        self.target = target;
        self
    }
}

pub(super) static PENDING: Mutex<Option<Permit>> = Mutex::new(None);
pub(super) struct Permit {
    pub token: String,
    until: Instant,
    window: String,
    op: String,
    rows: Vec<Row>,
    roots: Vec<Stamp>,
}
impl Permit {
    fn new(window: &str, op: &str, rows: Vec<Row>, roots: Vec<Stamp>) -> Self {
        let until = Instant::now() + Duration::from_secs(120);
        let token = format!(
            "{:016x}{:016x}",
            RandomState::new().hash_one(until),
            RandomState::new().hash_one(window)
        );
        Self {
            token,
            until,
            window: window.into(),
            op: op.into(),
            rows,
            roots,
        }
    }
    pub fn danger(window: &str, op: &str, plan: &Value) -> Result<Self> {
        let roots = plan["items"]
            .as_array()
            .ok_or_else(stale)?
            .iter()
            .map(|v| Stamp::new(Path::new(v["path"].as_str().ok_or_else(stale)?)))
            .collect::<Result<Vec<_>>>()?;
        if roots.is_empty() {
            return Err(stale());
        }
        Ok(Self::new(window, op, vec![], roots))
    }
    fn matches(&self, window: &str, op: &str, token: Option<String>) -> bool {
        self.until > Instant::now()
            && self.window == window
            && self.op == op
            && token.as_deref() == Some(&self.token)
    }
}

pub(super) fn require_danger(
    approval: Option<Permit>,
    window: &str,
    op: &str,
    plan: &Value,
    token: Option<String>,
) -> Result<()> {
    let approved = approval.ok_or_else(stale)?;
    if !approved.matches(window, op, token)
        || approved.roots != Permit::danger(window, op, plan)?.roots
    {
        return Err(stale());
    }
    Ok(())
}

fn description(name: &str) -> &'static str {
    match name {
        "Python 语音环境" => "用于 Python 转写与对齐，可能仍被自定义或备用配置引用。",
        "内部工程与设置" => "含旧工程、媒体副本及应用设置，可能是唯一副本。",
        "Codex 技能" => "提供剪辑工作流程和指令，重置和卸载也会保留。",
        "Codex 集成" => "本地命令行工具、媒体工具和连接记录，始终保留。",
        "语音设置" => "记录自定义模型与运行环境的位置。",
        "界面持久数据" => "可能包含旧工程、录音副本、最近项目和编辑记录。",
        "偏好与窗口状态" => "保存应用偏好和上次窗口状态。",
        "日志" => "排查异常时使用，无法确认哪些记录可安全移除。",
        "网络存储" => "可能包含持久连接状态，不作为临时缓存清理。",
        "界面与其他缓存" => "含未能确认用途的界面或系统管理文件。",
        "模型与组件" => "安装记录、共享文件或未识别的安装目录。",
        _ => "无法确认可以重建，已保护。",
    }
}

fn inventory(
    home: &Path,
    namespace: Option<&str>,
    known: &[String],
) -> Result<(Vec<Row>, u64, u64)> {
    let overview = run_at(home, "inspect", false)?;
    let mut rows = Vec::new();
    let mut info = std::collections::BTreeMap::<String, Row>::new();
    for item in overview["items"].as_array().ok_or_else(stale)? {
        let name = item["name"].as_str().ok_or_else(stale)?;
        let path = PathBuf::from(item["path"].as_str().ok_or_else(stale)?);
        let mut bytes = item["bytes"].as_u64().unwrap_or_default();
        if name == "模型与组件" {
            for row in optional::rows(&path)? {
                bytes = bytes.saturating_sub(row.bytes);
                rows.push(row);
            }
            let variants = path.join("native-profiles");
            if check(&variants).is_ok() && variants.is_dir() {
                let n = size(&variants, &mut HashSet::new())?.min(bytes);
                if n > 0 {
                    bytes -= n;
                    rows.push(Row::info(
                        "native-profiles",
                        "独立原生语音方案",
                        "本机原生方案目录，可能正在使用。可在「模型与组件」查看兼容方案。",
                        vec![variants],
                        n,
                    ));
                }
            }
            if bytes == 0 {
                continue;
            }
        } else if name == "界面与其他缓存" {
            for scope in [ID, "podcast-desktop"] {
                let cache = home
                    .join("Library/Caches")
                    .join(scope)
                    .join("WebKit/NetworkCache");
                if !cache.starts_with(&path) || check(&cache).is_err() || !cache.is_dir() {
                    continue;
                }
                let n = size(&cache, &mut HashSet::new())?.min(bytes);
                if n == 0 {
                    continue;
                }
                bytes -= n;
                let current = namespace == Some(scope);
                let label = if current {
                    "界面缓存"
                } else if scope == ID {
                    "安装版界面缓存"
                } else {
                    "开发版界面缓存"
                };
                let note = if current {
                    "重新加载界面资源，不影响工程和偏好。大小按网络缓存估算。"
                } else {
                    "不属于当前窗口或无法确认归属，需在对应版本中清理。"
                };
                let row = Row::info(
                    &format!("disk:{scope}"),
                    label,
                    note,
                    vec![cache.clone()],
                    n,
                );
                rows.push(if current {
                    row.offer(Target::Disk(scope.into(), Stamp::new(&cache)?))
                } else {
                    row
                });
            }
            if bytes == 0 {
                continue;
            }
        }
        let row = info.entry(name.to_owned()).or_insert_with(|| {
            Row::info(&format!("info:{name}"), name, description(name), vec![], 0)
        });
        row.bytes += bytes;
        row.paths.push(path);
    }
    let projects = projects::rows(known, home)?;
    let external = projects.iter().map(|r| r.bytes).sum();
    rows.extend(projects);
    rows.extend(info.into_values());
    rows.push(Row::info(
        "app",
        "应用与内置工具",
        "含基础 FFmpeg 和命令行工具，不计入应用数据。",
        vec![],
        0,
    ));
    rows.push(Row::info(
        "original",
        "工程、原始录音和导出",
        "不搜索或删除外部文件。下方重置仅用于主动移除应用数据。",
        vec![],
        0,
    ));
    Ok((
        rows,
        overview["bytes"].as_u64().unwrap_or_default(),
        external,
    ))
}

fn chosen(rows: Vec<Row>, selected: &[String]) -> Result<Vec<Row>> {
    let wanted: HashSet<_> = selected.iter().collect();
    if selected.is_empty() || wanted.len() != selected.len() {
        return Err(stale());
    }
    let result: Vec<_> = rows
        .into_iter()
        .filter(|r| wanted.contains(&r.id) && r.group != "locked")
        .collect();
    if result.len() != selected.len() {
        return Err(stale());
    }
    Ok(result)
}

fn execute(rows: &[Row], home: &Path, namespace: Option<&str>) -> Result<(bool, Vec<Value>)> {
    let mut disk = false;
    let mut locks = Vec::<File>::new();

    let components = home
        .join("Library/Application Support")
        .join(ID)
        .join("components");
    let changes_components = rows
        .iter()
        .any(|r| matches!(&r.target, Target::Optional { .. } | Target::Downloads(_)));
    if changes_components {
        check_activity(&home.join(".local/share/podcast-desktop/agent/activity"))?;
        locks.push(optional::installer_guard(&components)?);
        if rows
            .iter()
            .any(|r| matches!(&r.target, Target::Optional { .. }))
        {
            locks.push(optional::exclusive_use(&components)?);
        }
    }
    // Preflight every item before the first unlink. Keep all usage locks alive.
    for row in rows {
        match &row.target {
            Target::Locked => return Err(stale()),
            Target::Disk(scope, stamp) => {
                if namespace != Some(scope.as_str()) {
                    return Err(stale());
                }
                stamp.verify()?;
                disk = true;
            }
            Target::Downloads(files) => {
                if *files != optional::parts(&components)? {
                    return Err(stale());
                }
            }
            Target::Optional { name, dir, files } => {
                dir.verify()?;
                optional::verify(&components, name, dir, files)?;
            }
            Target::Project {
                database,
                sources,
                guard,
                files,
            } => {
                locks.push(projects::lock(database, sources, guard, files)?);
            }
        }
    }
    Ok((disk, outcomes(rows, apply_row)))
}

fn outcomes(rows: &[Row], apply: impl Fn(&Target) -> Result<()>) -> Vec<Value> {
    rows.iter().map(|row|{
        let outcome=apply(&row.target);
        json!({"id":row.id,"name":row.name,"success":outcome.is_ok(),"message":outcome.err().map(|e|format!("部分文件可能已移除。{}",e.message))})
    }).collect()
}

pub(super) fn disk_error(result: &mut Value, message: String) {
    if let Some(status) = result["results"].as_array_mut().and_then(|items| {
        items
            .iter_mut()
            .find(|r| r["id"].as_str().is_some_and(|id| id.starts_with("disk:")))
    }) {
        status["success"] = json!(false);
        status["message"] = json!(message);
    }
}

fn apply_row(target: &Target) -> Result<()> {
    match target {
        Target::Downloads(files)
        | Target::Optional { files, .. }
        | Target::Project { files, .. } => {
            if let Target::Project { database, .. } = target {
                crate::project::retention::disable(&database.path)?;
            }
            for stamp in files {
                stamp.unlink()?;
            }
            if let Target::Optional { dir, .. } = target {
                dir.unlink_at(true)?;
            }
        }
        Target::Disk(..) => {} // handled by WebKit after filesystem work
        Target::Locked => return Err(stale()),
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "keep the storage request, approval and pending permit visible at the boundary"
)]
pub(super) fn select(
    home: &Path,
    namespace: Option<&str>,
    window: String,
    op: &str,
    apply: bool,
    known: Vec<String>,
    selected: Vec<String>,
    token: Option<String>,
    approval: Option<Permit>,
    pending: &mut Option<Permit>,
) -> Result<(Value, bool)> {
    if !matches!(op, "inspect" | "clean")
        || known.len() > projects::LIMIT
        || selected.len() > projects::LIMIT + 8
        || !cfg!(target_os = "macos")
    {
        return Err(unsafe_path());
    }
    if apply && op == "inspect" {
        return Err(unsafe_path());
    }
    let (rows, bytes, project_bytes) = inventory(home, namespace, &known)?;
    if op == "inspect" {
        return Ok((
            json!({"items":rows,"bytes":bytes,"projectBytes":project_bytes}),
            false,
        ));
    }
    let rows = chosen(rows, &selected)?;
    // Verify the specific selected package before offering confirmation. Files
    // and the component dependency graph are checked again under lock at apply.
    if !apply {
        for row in &rows {
            if let Target::Optional { name, dir, files } = &row.target {
                let parent = dir.path.parent().ok_or_else(stale)?;
                optional::verify(parent, name, dir, files)?;
            }
        }
    }
    let bytes: u64 = rows.iter().map(|row| row.bytes).sum();
    let mut result = json!({"items":rows,"bytes":bytes,"applied":apply});
    if !apply {
        let permit = Permit::new(&window, op, rows, vec![]);
        result["token"] = json!(permit.token);
        *pending = Some(permit);
        return Ok((result, false));
    }
    let permit = approval.ok_or_else(stale)?;
    if !permit.matches(&window, op, token) || permit.rows != rows {
        return Err(stale());
    }
    let (disk, results) = execute(&rows, home, namespace)?;
    result["results"] = json!(results);
    Ok((result, disk))
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
