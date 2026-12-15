//! Only retain the PCM already requested, never a reader or a decoder lease.
use super::{Asset, Error, Result};
use crate::pcm_cache::{FRAME_BYTES, StreamingPcm};
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::{Path, PathBuf},
    rc::Rc,
};

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_WINDOWS: usize = 3;
const FRAME: usize = FRAME_BYTES as usize;

struct Window {
    root: PathBuf,
    asset: String,
    // The PCM media key includes the source path, stream, size and file revision.
    revision: String,
    start: u64,
    pcm: Rc<Vec<u8>>,
}

impl Window {
    fn covered(
        &self,
        root: &Path,
        asset: &str,
        revision: &str,
        start: u64,
        len: usize,
    ) -> Option<Samples> {
        if self.root != root || self.asset != asset || self.revision != revision {
            return None;
        }
        let offset = usize::try_from(start.checked_sub(self.start)?)
            .ok()?
            .checked_mul(FRAME)?;
        (offset.checked_add(len)? <= self.pcm.len()).then(|| Samples {
            data: self.pcm.clone(),
            offset,
            len,
        })
    }
}

pub(super) struct Samples {
    data: Rc<Vec<u8>>,
    offset: usize,
    len: usize,
}

impl Samples {
    pub(super) fn bytes(&self) -> &[u8] {
        &self.data[self.offset..self.offset + self.len]
    }
}

// A queue runs synchronously on one thread. Clear at job boundaries, including
// early returns, so a recycled thread never hands samples to a different job.
thread_local! {
    static RECENT: RefCell<VecDeque<Window>> = const { RefCell::new(VecDeque::new()) };
}

pub(super) struct Scope;

pub(super) fn scope() -> Scope {
    clear();
    Scope
}

impl Drop for Scope {
    fn drop(&mut self) {
        clear();
    }
}

pub(super) fn clear() {
    RECENT.with_borrow_mut(VecDeque::clear);
}

fn remember(window: Window) {
    if window.pcm.capacity() > MAX_BYTES {
        return;
    }
    RECENT.with_borrow_mut(|windows| {
        while windows.len() >= MAX_WINDOWS
            || windows.iter().map(|w| w.pcm.capacity()).sum::<usize>() + window.pcm.capacity()
                > MAX_BYTES
        {
            windows.pop_back();
        }
        windows.push_front(window);
    });
}

pub(super) fn read(
    root: &Path,
    asset: &Asset,
    stream: usize,
    start: u64,
    frames: usize,
    cancelled: impl Fn() -> bool,
) -> Result<Samples> {
    let len = frames
        .checked_mul(FRAME)
        .ok_or_else(|| Error::new("SPEECH_DURATION", "语音区间过长。"))?;
    let end = start
        .checked_add(frames as u64)
        .ok_or_else(|| Error::new("SPEECH_DURATION", "语音区间过长。"))?;
    // Reopen even for a hit: this validates the asset/track, acquires the project
    // guard and computes the up-to-date revision once, as on a normal read.
    let mut reader = StreamingPcm::new(root, asset, stream)?;
    if len <= MAX_BYTES
        && let Some(key) = reader.sequential_revision(end)
        && let Some(hit) = RECENT.with_borrow(|windows| {
            windows
                .iter()
                .find_map(|w| w.covered(root, &asset.id, key, start, len))
        })
    {
        if cancelled() {
            return Err(Error::new("PLAYBACK_STOPPED", "试听已停止。"));
        }
        reader.verify_source()?;
        return Ok(hit);
    }
    let mut data = vec![0; len];
    reader.read_speech(start, &mut data, &cancelled)?;
    let data = Rc::new(data);
    if len <= MAX_BYTES
        && let Some(key) = reader.sequential_revision(end)
    {
        if cancelled() {
            return Err(Error::new("PLAYBACK_STOPPED", "试听已停止。"));
        }
        reader.verify_source()?;
        remember(Window {
            root: root.into(),
            asset: asset.id.clone(),
            revision: key.into(),
            start,
            pcm: data.clone(),
        });
    }
    // The caller receives only the exact raw slice. Its first frame (not the
    // enclosing window's first frame) anchors the original 3:1 conversion.
    Ok(Samples {
        data,
        offset: 0,
        len,
    })
}

#[cfg(test)]
mod tests;
