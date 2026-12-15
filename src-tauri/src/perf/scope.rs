//! One timed CLI queue plus scoped waveform/PCM helpers. No mutable preference,
//! global audio mode, process environment or desktop project participates.
use super::*;
use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

#[derive(Default)]
pub(crate) struct Counters {
    pub launches: AtomicUsize,
    pub transcriptions: AtomicUsize,
    pub warmed: AtomicUsize,
    pub nonzero_audio: AtomicBool,
    pub background_launches: AtomicUsize,
    pub worker_peak: [AtomicUsize; 4],
    pub bad_receipt: AtomicBool,
}

pub(crate) struct Trial {
    pub route: components::profiles::Route,
    pub asr: Option<asr::Diagnostic>,
    pub prefetch: bool,
    pub pipeline: bool,
    pub fa_probe: Option<super::asr::Diagnostic>,
    pub align_threads: u8,
    pub asr_threads: u8,
    pub windows: u8,
    pub seek: bool,
    pub timeline: Option<Arc<timeline::Trace>>,
    pub deadline: Instant,
    pub count: Counters,
}

thread_local! {
    static CURRENT: RefCell<Option<(Arc<Trial>,bool)>> = const { RefCell::new(None) };
}

pub(crate) struct Guard(Option<(Arc<Trial>, bool)>);

impl Drop for Guard {
    fn drop(&mut self) {
        CURRENT.replace(self.0.take());
    }
}

pub(crate) fn enter(trial: Arc<Trial>, background: bool) -> Guard {
    Guard(CURRENT.replace(Some((trial, background))))
}

pub(crate) fn current() -> Option<Arc<Trial>> {
    CURRENT.with_borrow(|value| value.as_ref().map(|(trial, _)| trial.clone()))
}

pub(super) fn trace() -> Option<Arc<timeline::Trace>> {
    CURRENT.with_borrow(|current| current.as_ref()?.0.timeline.clone())
}

pub(crate) fn active() -> bool {
    CURRENT.with_borrow(Option::is_some)
}

pub(crate) fn launched() {
    CURRENT.with_borrow(|value| {
        if let Some((trial, background)) = value {
            trial.count.launches.fetch_add(1, Ordering::Relaxed);
            if *background {
                trial
                    .count
                    .background_launches
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    });
}

// A model can emit words even for an all-zero WAV. Inspect only the payload
// already in memory, and stop checking once a single non-zero sample is found.
// This guards digital silence; it is not a voice-activity classifier.
pub(crate) fn observe_pcm16(bytes: &[u8]) {
    CURRENT.with_borrow(|value| {
        if let Some((trial, false)) = value
            && !trial.count.nonzero_audio.load(Ordering::Relaxed)
            && bytes.iter().any(|b| *b != 0)
        {
            trial.count.nonzero_audio.store(true, Ordering::Relaxed);
        }
    });
}

pub(crate) fn warmed(blocks: usize) {
    CURRENT.with_borrow(|value| {
        if let Some((trial, true)) = value {
            trial.count.warmed.fetch_add(blocks, Ordering::Relaxed);
        }
    });
}

static STOP: AtomicBool = AtomicBool::new(false);
pub(crate) fn cancelled() -> bool {
    CURRENT.with_borrow(|value| {
        value.as_ref().is_some_and(|(trial, _)| {
            STOP.load(Ordering::Relaxed) || Instant::now() >= trial.deadline
        })
    })
}

pub(crate) fn check() -> Result<()> {
    if !cancelled() {
        return Ok(());
    }
    if STOP.load(Ordering::Relaxed) {
        Err(Error::new("PERF_CANCELLED", "性能对比已取消。"))
    } else {
        Err(Error::new("PERF_TIMEOUT", "本轮语音处理超时，已停止。"))
    }
}

// Only installed by the single-use CLI process; the application never invokes
// this runner. Ctrl-C/SIGTERM unwinds the queue and its TempDir cooperatively.
#[cfg(target_os = "macos")]
pub(super) fn interruptible() -> Result<impl Drop> {
    struct Signals(Vec<(i32, libc::sighandler_t)>);
    impl Drop for Signals {
        fn drop(&mut self) {
            for &(signal, action) in &self.0 {
                // SAFETY: restore precisely the handlers returned by signal below.
                unsafe {
                    libc::signal(signal, action);
                }
            }
        }
    }
    extern "C" fn cancel(_: i32) {
        STOP.store(true, Ordering::Relaxed);
    }
    STOP.store(false, Ordering::Relaxed);
    let mut signals = Signals(vec![]);
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: the handler does only an async-signal-safe atomic store.
        let old = unsafe { libc::signal(signal, cancel as *const () as libc::sighandler_t) };
        if old == libc::SIG_ERR {
            return Err(Error::new("PERF_SIGNAL", "无法设置取消处理。"));
        }
        signals.0.push((signal, old));
    }
    Ok(signals)
}
