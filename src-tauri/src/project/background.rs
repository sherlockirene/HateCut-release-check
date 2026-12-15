//! Only a desktop window can relinquish its own workers. A command queued
//! before leaving must not start a decoder after maintenance or a new mount.
use super::{
    error::{Error, Result},
    store::Store,
};
use crate::agent;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{
            AtomicBool, AtomicU64, AtomicUsize,
            Ordering::{AcqRel, Acquire, Relaxed, Release},
        },
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Work {
    stop: AtomicBool,
    background: AtomicBool,
    pub(crate) speech: AtomicBool,
    waves: AtomicUsize,
    pub(crate) retaining: AtomicUsize,
    // Contiguous tail of change numbers actually published by this worker.
    changes: Mutex<(u64, u64)>,
}
impl Work {
    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Acquire)
    }
    pub(crate) fn detached(&self) -> bool {
        self.background.load(Acquire)
    }
    pub(crate) fn published(&self, change: u64) {
        let mut range = self.changes.lock().unwrap();
        if range.1.checked_add(1) != Some(change) {
            range.0 = change;
        }
        range.1 = change;
    }
    pub(crate) fn accepts(&self, before: u64, after: u64) -> bool {
        let range = self.changes.lock().unwrap();
        before == after || (before < after && before + 1 >= range.0 && after <= range.1)
    }
}

struct Entry {
    owner: String,
    serial: u64,
    attached: bool,
    reserved: bool,
    preview: bool,
    work: Arc<Work>,
}

type Registry = BTreeMap<String, Entry>;
static ENTRIES: Mutex<Registry> = Mutex::new(BTreeMap::new());
static SERIAL: AtomicU64 = AtomicU64::new(1);
pub(crate) const LIMIT: Duration = Duration::from_secs(10);

fn closed() -> Error {
    Error::new("AUDIO_CLOSED", "此窗口的音频任务已结束。")
}
fn busy() -> Error {
    Error::new("PROJECT_BUSY", "项目在其他窗口打开或正在维护，请稍后重试。")
}
pub(crate) fn timeout() -> Error {
    Error::new(
        "AUDIO_DRAIN_TIMEOUT",
        "后台音频仍在收尾，未执行清理或删除。请稍后重试；如有其他窗口、命令行或导出任务，请先结束。",
    )
}
fn prune(entries: &mut Registry) {
    entries.retain(|_, e| e.attached || e.preview || e.reserved || Arc::strong_count(&e.work) > 1);
}

pub(crate) fn open(path: &Path, owner: &str) -> Result<u64> {
    let key = agent::identity(path)?;
    let until = Instant::now() + LIMIT;
    loop {
        let mut entries = ENTRIES.lock().unwrap();
        prune(&mut entries);
        let serial = SERIAL.fetch_add(1, Relaxed);
        if let Some(e) = entries.get_mut(&key) {
            if e.reserved || e.owner != owner {
                return Err(busy());
            }
            if e.work.stopped() && Arc::strong_count(&e.work) > 1 {
                drop(entries);
                if Instant::now() >= until {
                    return Err(timeout());
                }
                std::thread::sleep(Duration::from_millis(35));
                continue;
            }
            if Arc::strong_count(&e.work) == 1 {
                e.work = Arc::default();
            }
            e.attached = true;
            e.serial = serial;
            e.preview = false;
            e.work.background.store(false, Release);
        } else {
            entries.insert(
                key,
                Entry {
                    owner: owner.to_owned(),
                    serial,
                    attached: true,
                    reserved: false,
                    preview: false,
                    work: Arc::default(),
                },
            );
        }
        return Ok(serial);
    }
}

pub(crate) fn acquire(path: &Path, owner: &str, serial: u64) -> Result<Arc<Work>> {
    let key = agent::identity(path)?;
    let entries = ENTRIES.lock().unwrap();
    let e = entries
        .get(&key)
        .filter(|e| e.serial == serial && e.attached && !e.reserved && e.owner == owner)
        .ok_or_else(closed)?;
    Ok(e.work.clone())
}

pub(crate) struct Wave(pub(crate) Arc<Work>);
impl Wave {
    pub(crate) fn new(work: Arc<Work>) -> Self {
        work.waves.fetch_add(1, AcqRel);
        Self(work)
    }
}
impl Drop for Wave {
    fn drop(&mut self) {
        self.0.waves.fetch_sub(1, AcqRel);
    }
}

pub(crate) fn busy_now(path: &Path, owner: &str, serial: u64) -> Result<bool> {
    let work = acquire(path, owner, serial)?;
    Ok(work.retaining.load(Acquire) > 0
        || work.waves.load(Acquire) > 0
        || work.speech.load(Acquire)
        || (Arc::strong_count(&work) > 2 && Store::open(path)?.speech_pending()?))
}

pub(crate) fn leave(path: &Path, owner: &str, serial: u64, pause: bool) -> Result<()> {
    let key = agent::identity(path)?;
    let mut entries = ENTRIES.lock().unwrap();
    let e = entries
        .get_mut(&key)
        .filter(|e| e.serial == serial && e.owner == owner && !e.reserved)
        .ok_or_else(closed)?;
    if e.attached {
        if pause {
            e.work.stop.store(true, Release);
        }
        e.attached = false;
        e.work.background.store(true, Release);
    }
    Ok(())
}
pub(crate) fn close_window(owner: &str) {
    let mut entries = ENTRIES.lock().unwrap();
    for e in entries.values_mut().filter(|e| e.owner == owner) {
        e.attached = false;
        e.preview = false;
        e.work.background.store(true, Release);
    }
    prune(&mut entries);
}

// Keep a single receiver per window for changes made while its delete
// confirmation is open. A preview never pauses or signals any task.
pub(crate) fn preview(path: &Path, owner: &str) -> Result<Option<(u64, Arc<Work>)>> {
    let key = agent::identity(path)?;
    let mut entries = ENTRIES.lock().unwrap();
    for e in entries.values_mut().filter(|e| e.owner == owner) {
        e.preview = false;
    }
    prune(&mut entries);
    let Some(e) = entries.get_mut(&key) else {
        return Ok(None);
    };
    if e.reserved || e.attached || e.owner != owner {
        return Err(busy());
    }
    e.preview = true;
    Ok(Some((e.serial, e.work.clone())))
}

pub(crate) struct Maintenance {
    key: String,
    pub(crate) serial: u64,
    work: Arc<Work>,
}
impl Maintenance {
    pub(crate) fn lock(path: &Path, owner: &str) -> Result<Self> {
        let key = agent::identity(path)?;
        let mut entries = ENTRIES.lock().unwrap();
        prune(&mut entries);
        let e = entries.entry(key.clone()).or_insert_with(|| Entry {
            owner: owner.to_owned(),
            serial: 0,
            attached: false,
            reserved: false,
            preview: false,
            work: Arc::default(),
        });
        if e.reserved || e.attached || e.owner != owner {
            return Err(busy());
        }
        e.reserved = true;
        Ok(Self {
            key,
            serial: e.serial,
            work: e.work.clone(),
        })
    }
    pub(crate) fn work(&self) -> &Work {
        &self.work
    }
    pub(crate) fn verify(&self, path: &Path) -> Result<()> {
        if self.key != agent::identity(path)? {
            return Err(Error::new("PROJECT_CHANGED", "项目已变化，请重新确认。"));
        }
        Ok(())
    }
    pub(crate) fn stop(&self, deadline: Instant) -> Result<()> {
        self.work.stop.store(true, Release);
        // Registry + this reservation. Every live owner task must drop its
        // ticket (after all nested readers and child processes) before edits.
        while Arc::strong_count(&self.work) > 2 {
            if Instant::now() >= deadline {
                return Err(timeout());
            }
            std::thread::sleep(Duration::from_millis(35));
        }
        Ok(())
    }
}
impl Drop for Maintenance {
    fn drop(&mut self) {
        if let Some(e) = ENTRIES.lock().unwrap().get_mut(&self.key) {
            e.reserved = false;
        }
    }
}
