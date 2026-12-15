//! A short advisory signal, not a queue. The realtime device callback never
//! locks. Only changes in producer pressure touch this per-project table.
use super::Path;
use std::{cell::Cell, collections::BTreeMap, path::PathBuf, sync::Mutex};

static URGENT: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());

pub(crate) struct PlaybackPressure<'a> {
    root: &'a Path,
    low: Cell<bool>,
}

impl<'a> PlaybackPressure<'a> {
    pub(crate) fn preparing(root: &'a Path) -> Self {
        let pressure = Self {
            root,
            low: Cell::new(false),
        };
        pressure.set(true);
        pressure
    }

    pub(crate) fn set(&self, low: bool) {
        if self.low.replace(low) == low {
            return;
        }
        let mut active = URGENT.lock().unwrap();
        if low {
            *active.entry(self.root.to_path_buf()).or_insert(0) += 1;
        } else if let Some(count) = active.get_mut(self.root) {
            *count -= 1;
            if *count == 0 {
                active.remove(self.root);
            }
        }
    }
}

impl Drop for PlaybackPressure<'_> {
    fn drop(&mut self) {
        self.set(false);
    }
}

pub(crate) fn urgent(root: &Path) -> bool {
    URGENT.lock().unwrap().contains_key(root)
}
