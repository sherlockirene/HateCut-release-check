//! Per-project preference, outside editing history and transcript state. Only
//! opted-in projects gain the optional table. A deliberate clear also disarms
//! future fills; the caller already owns the exclusive PCM maintenance guard.
use super::{background::Work, error::Result, store::Store};
use crate::{
    live::Error,
    pcm_cache::{
        self,
        retained::{self, Progress},
    },
};
use rusqlite::{Connection, OpenFlags};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering::AcqRel,
};

const DEFAULT_MIB: u32 = 2048;
const BUDGET_SCHEMA: &str = "CREATE TABLE playback_block_budget (id INTEGER PRIMARY KEY CHECK(id = 1), mib INTEGER NOT NULL)";

pub(super) fn budget_mib(value: Option<u32>) -> Result<u32> {
    match value.unwrap_or(DEFAULT_MIB) {
        n @ (512 | 1024 | 2048 | 4096 | 8192 | 16384) => Ok(n),
        _ => Err(Error::new(
            "PCM_INVALID_BUDGET",
            "请选择列表中的按需缓存上限。",
        )),
    }
}

const SCHEMA: &str = "CREATE TABLE playback_retention (id INTEGER PRIMARY KEY CHECK(id = 1))";

pub(crate) fn database(root: &Path) -> Option<PathBuf> {
    if root.extension()? != "pcm-cache" {
        return None;
    }
    let db = root.with_extension("");
    db.is_file().then_some(db)
}

fn enabled(db: &Connection) -> Result<bool> {
    let known: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
                       WHERE type='table' AND name='playback_retention' AND sql=?1)",
        [SCHEMA],
        |row| row.get(0),
    )?;
    Ok(known
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM playback_retention WHERE id=1)",
            [],
            |row| row.get(0),
        )?)
}
fn read_only(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        super::deletion::local_path(path)?,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(std::time::Duration::ZERO)?;
    db.pragma_update(None, "trusted_schema", false)?;
    Ok(db)
}
fn read(path: &Path) -> Result<bool> {
    enabled(&read_only(path)?)
}

// Only called by the existing throttled sweep, never on a hot read. Failure to
// read project settings must not evict a retained cache. No table on legacy files.
pub(crate) fn block_budget(root: &Path) -> Result<Option<u64>> {
    let mut amount = DEFAULT_MIB;
    if let Some(path) = database(root) {
        let db = read_only(&path)?;
        if enabled(&db)? {
            return Ok(None);
        }
        let custom: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master
                           WHERE type='table' AND name='playback_block_budget' AND sql=?1)",
            [BUDGET_SCHEMA],
            |row| row.get(0),
        )?;
        if custom {
            let stored = db.query_row(
                "SELECT (SELECT mib FROM playback_block_budget WHERE id=1)",
                [],
                |row| row.get::<_, Option<i64>>(0),
            )?;
            amount = budget_mib(stored.and_then(|n| u32::try_from(n).ok())).unwrap_or(DEFAULT_MIB);
        }
    }
    Ok(Some(u64::from(amount) * 1024 * 1024))
}

pub(crate) fn pinned(root: &Path) -> bool {
    database(root).is_some_and(|db| read(&db).unwrap_or(true))
}
pub(crate) fn disable(path: &Path) -> Result<()> {
    if !read(path)? {
        return Ok(());
    }
    let db = Connection::open_with_flags(
        super::deletion::local_path(path)?,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.pragma_update(None, "trusted_schema", false)?;
    let tx = db.unchecked_transaction()?;
    if enabled(&tx)? {
        let trigger: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master
                           WHERE type='trigger' AND tbl_name='playback_retention')",
            [],
            |row| row.get(0),
        )?;
        if trigger {
            return Err(Error::new(
                "CACHE_POLICY_CHANGED",
                "缓存设置已变化，未清理。",
            ));
        }
        tx.execute("DELETE FROM playback_retention WHERE id=1", [])?;
    }
    tx.commit()?;
    Ok(())
}

struct Active<'a>(&'a Work);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.retaining.fetch_sub(1, AcqRel);
    }
}
impl Store {
    pub(crate) fn retain_playback(&self) -> Result<bool> {
        enabled(&self.connect(false)?)
    }
    // Called on the staging database before the project is published.
    pub(super) fn set_initial_cache(&self, retain: bool, budget_mib: u32) -> Result<()> {
        if !retain && budget_mib == DEFAULT_MIB {
            return Ok(());
        }
        if retain {
            retained::check_new(&self.0, &self.snapshot()?.assets)?;
        }
        let mut db = self.connect(false)?;
        let tx = db.transaction()?;
        if retain {
            tx.execute_batch(SCHEMA)?;
            tx.execute("INSERT INTO playback_retention VALUES(1)", [])?;
        }
        // Separate preference survives explicit clearing of full retention.
        if budget_mib != DEFAULT_MIB {
            tx.execute_batch(BUDGET_SCHEMA)?;
            tx.execute(
                "INSERT INTO playback_block_budget VALUES(1, ?1)",
                [budget_mib],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn fill_retained(
        &self,
        work: &Work,
        send: impl FnMut(Progress),
    ) -> Result<Option<Progress>> {
        if !enabled(&self.connect(false)?)? {
            return Ok(None);
        }
        work.retaining.fetch_add(1, AcqRel);
        let _active = Active(work);
        let root = pcm_cache::directory(&self.0);
        let _guard = retained::lease(&root, || work.stopped())?;
        // A clear may have acquired and released the exclusive guard since
        // the first check. A stale queued command must not rebuild the cache.
        if !enabled(&self.connect(false)?)? {
            return Ok(None);
        }
        let assets = self.snapshot()?.assets;
        if assets.is_empty() {
            return Ok(None);
        }
        let state = retained::fill(&root, &assets, work, send)?;
        let current = self.snapshot()?.assets;
        if !retained::same_sources(&assets, &current) {
            return Err(Error::new(
                "PCM_SOURCE_CHANGED",
                "素材已变更，正在等待重新核对缓存。",
            ));
        }
        // Last coverage check is deliberately after all child processes exit.
        retained::verified(&root, &assets, state).map(Some)
    }
}
