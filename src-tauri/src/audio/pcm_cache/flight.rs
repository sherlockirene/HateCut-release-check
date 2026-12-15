//! Same-block demand is shared, not queued behind unrelated PCM work.
//! Only cold windows register. The weak index owns neither data nor workers;
//! disk locks remain authoritative across processes and for multi-block jobs.
use super::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
};

type Key = (PathBuf, u64); // project + source revision + stream + first/last frame
static IN_FLIGHT: Mutex<BTreeMap<Key, Weak<Flight>>> = Mutex::new(BTreeMap::new());

pub(super) struct Flight {
    key: Key,
    decoder: Mutex<Option<Decoder>>,
}

impl Flight {
    pub(super) fn join(path: &Path, part: Range) -> Arc<Self> {
        let key = (path.to_owned(), part.end);
        let mut index = IN_FLIGHT.lock().unwrap();
        if let Some(ticket) = index.get(&key).and_then(Weak::upgrade) {
            return ticket;
        }
        let ticket = Arc::new(Self {
            key: key.clone(),
            decoder: Mutex::new(None),
        });
        index.insert(key, Arc::downgrade(&ticket));
        ticket
    }

    // Only consulted when a speech batch's own consumer withdraws.
    pub(super) fn waiting(path: PathBuf, part: Range) -> bool {
        IN_FLIGHT
            .lock()
            .unwrap()
            .get(&(path, part.end))
            .is_some_and(|v| v.strong_count() != 0)
    }

    pub(super) fn attach(&self, decoder: Decoder) {
        // The file lock taken by start_block precludes a second writer.
        *self.decoder.lock().unwrap() = Some(decoder);
    }

    // Any live consumer may advance publication if the original one left.
    // Never wait here for the process, nor hold the shared index while polling.
    pub(super) fn poll(
        &self,
        asset: &Asset,
        stream: usize,
        revision: &str,
        part: Range,
        reader: Option<&StreamingPcm<'_>>,
    ) -> Result<bool> {
        let mut slot = self.decoder.lock().unwrap();
        if slot.is_none() {
            let Some(reader) = reader else {
                return Ok(true);
            };
            *slot = reader.start_block(part)?;
        }
        let Some(child) = slot.as_mut() else {
            return Ok(false);
        };
        let ready =
            playback_prefetch::publish_if_ready(child, asset, stream, revision, part, &self.key.0);
        if !matches!(ready, Ok(false)) {
            slot.take();
        }
        ready
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        let mut index = IN_FLIGHT.lock().unwrap();
        if index
            .get(&self.key)
            .is_some_and(|w| std::ptr::eq(w.as_ptr(), self))
        {
            index.remove(&self.key);
        }
        // The decoder (if still present) stops outside the registry lock.
    }
}

// Transport consumes one request at a time. Keep at most its interrupted
// block until the next request identifies its first actual source frame.
// The cloned project guard covers this short gap, including a concurrent clear.
#[derive(Default)]
pub(crate) struct Jump(Option<(Arc<Flight>, File)>);

impl Jump {
    pub(super) fn handoff(&mut self, ticket: &Arc<Flight>, guard: &File) {
        if let Ok(file) = guard.try_clone() {
            self.0 = Some((ticket.clone(), file));
        }
    }

    pub(super) fn retain_matching(&mut self, reader: &StreamingPcm<'_>, start: u64) {
        if let Some((ticket, _)) = &self.0 {
            let part = reader.block_range(start);
            if reader.indexed.is_none()
                || ticket.key.1 != part.end
                || ticket.key.0 != reader.block_path(part, "f32le")
            {
                self.clear();
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.take();
    }
}
