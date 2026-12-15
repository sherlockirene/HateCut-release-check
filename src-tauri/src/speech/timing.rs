//! One project-level wall clock independent of opt-in developer capture.
//! No event log, transcript or audio. Only the exclusive queue owner may
//! start/end a round; an empty stage or a model reply is not a drain signal.
use super::Request;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    Prepare,
    Vad,
    Transcribe,
    Align,
    Annotate,
    Punctuate,
    Waveform,
}

// Account for concurrent intervals in constant space. If two calls overlap,
// a second of overlap counts twice here, but only once in the queue clock.
#[derive(Default, Clone, Copy)]
struct Meter {
    at: Option<Instant>,
    total: Duration,
    running: u32,
    count: u64,
}
impl Meter {
    fn elapsed(&self, now: Instant) -> Duration {
        self.total
            + self.at.map_or(Duration::ZERO, |at| {
                now.saturating_duration_since(at) * self.running
            })
    }
    fn change(&mut self, now: Instant, start: bool) {
        self.total = self.elapsed(now);
        if start {
            self.count += 1;
            self.running += 1;
        } else {
            self.running = self.running.saturating_sub(1);
        }
        self.at = (self.running != 0).then_some(now);
    }
    fn report(&self, now: Instant) -> Value {
        json!({"ms":self.elapsed(now).as_secs_f64()*1000., "count":self.count, "running":self.running})
    }
}

#[derive(Default, PartialEq, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum State {
    #[default]
    Idle,
    Running,
    Paused,
    Finished,
    Interrupted,
}

#[derive(Default)]
struct Clock {
    state: State,
    start: Option<Instant>,
    end: Option<Instant>,
    meters: [Meter; 7],
}
impl Clock {
    fn active(&self) -> bool {
        matches!(self.state, State::Running | State::Paused)
    }
    fn claim(&mut self, now: Instant) {
        if !self.active() {
            self.meters[..Stage::Waveform as usize].fill(Meter::default());
            self.start = Some(now);
            self.end = None;
        }
        self.state = State::Running;
    }
    fn boundary(&mut self, now: Instant, state: State) {
        if self.active() {
            self.state = state;
            if !self.active() {
                self.end = Some(now);
            }
        }
    }
    fn report(&self, now: Instant) -> Value {
        let meter = |stage: Stage| self.meters[stage as usize].report(now);
        let elapsed = self.start.map_or(0, |at| {
            self.end
                .unwrap_or(now)
                .saturating_duration_since(at)
                .as_millis() as u64
        });
        json!({
            "state":self.state, "elapsedMs":elapsed, "waveform":meter(Stage::Waveform),
            "stages":{
                "prepare":meter(Stage::Prepare), "vad":meter(Stage::Vad),
                "transcribe":meter(Stage::Transcribe), "align":meter(Stage::Align),
                "annotate":meter(Stage::Annotate), "punctuate":meter(Stage::Punctuate)
            }
        })
    }
}

// A replaced project at the same path must not inherit the old summary.
// The app targets macOS, where device + inode + birth time track file identity.
#[cfg(unix)]
type Key = (u64, u64, Option<std::time::SystemTime>);
#[cfg(not(unix))]
type Key = std::path::PathBuf;
#[cfg(unix)]
fn key(path: &Path) -> Option<Key> {
    use std::os::unix::fs::MetadataExt;
    let m = path.metadata().ok()?;
    Some((m.dev(), m.ino(), m.created().ok()))
}
#[cfg(not(unix))]
fn key(path: &Path) -> Option<Key> {
    path.canonicalize().ok()
}

#[derive(Clone)]
pub(crate) struct Project(Arc<Mutex<Clock>>);
fn project(path: &Path, create: bool) -> Option<Project> {
    static PROJECTS: Mutex<VecDeque<(Key, Project)>> = Mutex::new(VecDeque::new());
    let id = key(path)?;
    let mut entries = PROJECTS.lock().ok()?;
    let value = if let Some(at) = entries.iter().position(|(k, _)| *k == id) {
        entries.remove(at)?.1
    } else {
        if !create {
            return None;
        }
        if entries.len() >= 8 {
            let idle = entries
                .iter()
                .position(|(_, p)| Arc::strong_count(&p.0) == 1)?;
            entries.remove(idle);
        }
        Project(Arc::default())
    };
    entries.push_back((id, value.clone()));
    Some(value)
}

// Cancellation can also be issued after a paused headless runner exited.
// Never freeze a still-running owner here: it may be draining its workers.
pub(crate) fn finish_paused(path: &Path) {
    if let Some(p) = project(path, false)
        && let Ok(mut clock) = p.0.lock()
        && clock.state == State::Paused
    {
        clock.boundary(Instant::now(), State::Finished);
    }
}

pub(crate) fn snapshot(path: &Path) -> Value {
    if let Some(project) = project(path, false)
        && let Ok(clock) = project.0.lock()
    {
        return clock.report(Instant::now());
    }
    Clock::default().report(Instant::now())
}

thread_local! {
    static PROJECT: RefCell<Option<Project>> = const { RefCell::new(None) };
}
pub(crate) fn capture() -> Option<Project> {
    PROJECT.with_borrow(Clone::clone)
}
pub(crate) struct Binding(Option<Project>);
pub(crate) fn attach(value: Option<Project>) -> Binding {
    Binding(PROJECT.replace(value))
}
impl Drop for Binding {
    fn drop(&mut self) {
        PROJECT.set(self.0.take());
    }
}

pub(crate) struct Queue {
    project: Option<Project>,
    _scope: Binding,
}
impl Queue {
    pub(crate) fn new(path: &Path) -> Self {
        let project = project(path, true);
        Self {
            _scope: attach(project.clone()),
            project,
        }
    }
    fn with(&self, f: impl FnOnce(&mut Clock)) {
        if let Some(p) = &self.project
            && let Ok(mut clock) = p.0.lock()
        {
            f(&mut clock);
        }
    }
    pub(crate) fn claim(&self) {
        self.with(|clock| clock.claim(Instant::now()));
    }
    pub(crate) fn active(&self) -> bool {
        self.project
            .as_ref()
            .is_some_and(|p| p.0.lock().is_ok_and(|clock| clock.active()))
    }
    pub(crate) fn drain(&self, paused: bool) {
        self.with(|clock| {
            clock.boundary(
                Instant::now(),
                if paused {
                    State::Paused
                } else {
                    State::Finished
                },
            )
        });
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        // A normal drain was recorded *before* the keep-warm loop. If the
        // queue aborted instead, never leave an orphaned running stopwatch.
        self.with(|c| {
            if c.state == State::Running {
                c.boundary(Instant::now(), State::Interrupted);
            }
        });
    }
}

pub(crate) struct Span {
    project: Project,
    stage: Stage,
}
impl Span {
    fn begin(p: Project, stage: Stage) -> Option<Self> {
        {
            let mut clock = p.0.lock().ok()?;
            if !matches!(stage, Stage::Waveform) && !clock.active() {
                return None;
            }
            clock.meters[stage as usize].change(Instant::now(), true);
        }
        Some(Self { project: p, stage })
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        if let Ok(mut clock) = self.project.0.lock() {
            clock.meters[self.stage as usize].change(Instant::now(), false);
        }
    }
}
pub(crate) fn stage(stage: Stage) -> Option<Span> {
    Span::begin(capture()?, stage)
}
pub(crate) fn waveform(path: &Path) -> Binding {
    attach(project(path, true))
}
pub(crate) fn request(request: &Request, annotation: bool) -> Option<Span> {
    stage(match request {
        Request::Transcribe { .. } if annotation => Stage::Annotate,
        Request::Transcribe { .. } => Stage::Transcribe,
        Request::Align { .. } => Stage::Align,
        Request::Vad { .. } => Stage::Vad,
        Request::Punctuate { .. } => Stage::Punctuate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_models_are_three_seconds_each_and_four_in_total() {
        let mut clock = Clock::default();
        let a = Instant::now();
        let at = |seconds| a + Duration::from_secs(seconds);
        clock.claim(a);
        clock.meters[Stage::Transcribe as usize].change(at(0), true);
        clock.meters[Stage::Align as usize].change(at(1), true);
        let running = clock.report(at(2));
        assert_eq!(running["elapsedMs"], 2000);
        assert_eq!(running["stages"]["align"]["ms"], 1000.);
        clock.meters[Stage::Transcribe as usize].change(at(3), false);
        clock.meters[Stage::Align as usize].change(at(4), false);
        clock.boundary(at(4), State::Finished);
        let frozen = clock.report(at(64));
        assert_eq!(frozen["elapsedMs"], 4000);
        for stage in ["align", "transcribe"] {
            assert_eq!(frozen["stages"][stage]["ms"], 3000.);
        }
        assert_eq!(frozen, clock.report(at(999)));
    }

    #[test]
    fn delayed_downstream_pause_and_parallel_preparation_do_not_reset_the_round() {
        let mut c = Clock::default();
        let zero = Instant::now();
        let at = |s| zero + Duration::from_secs(s);
        c.claim(at(0));
        let prepare = &mut c.meters[0];
        for (time, start) in [(0, true), (1, true), (3, false), (4, false)] {
            prepare.change(at(time), start);
        }
        assert_eq!(prepare.report(at(4))["ms"], 6000.);
        assert_eq!(c.report(at(6))["state"], "running");
        c.boundary(at(7), State::Paused);
        assert_eq!(c.report(at(9))["elapsedMs"], 9000);
        c.claim(at(10));
        c.meters[1].change(at(10), true);
        c.meters[1].change(at(11), false);
        c.boundary(at(11), State::Finished);
        assert_eq!(c.report(at(15))["elapsedMs"], 11000);
        assert_eq!(c.report(at(15))["stages"]["prepare"]["count"], 2);
        c.claim(at(22));
        assert_eq!(c.report(at(23))["elapsedMs"], 1000);
        assert_eq!(c.report(at(23))["stages"]["prepare"]["count"], 0);
    }

    #[test]
    fn no_sample_cap_and_no_stale_data_across_projects_or_replaced_files() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::write(&a, []).unwrap();
        std::fs::write(&b, []).unwrap();
        let owner = Queue::new(&a);
        owner.claim();
        let current = capture();
        std::thread::spawn(move || {
            let _worker = attach(current);
            for _ in 0..149 {
                drop(stage(Stage::Align));
            }
        })
        .join()
        .unwrap();
        let req = Request::Transcribe {
            audio: &a,
            owned_start_ms: 0,
            owned_end_ms: 1,
        };
        drop(request(&req, true));
        let live = snapshot(&a);
        assert_eq!(live["stages"]["align"]["count"], 149);
        assert_eq!(live["stages"]["annotate"]["count"], 1);
        assert_eq!(live["stages"]["transcribe"]["count"], 0);
        assert_eq!(snapshot(&b)["state"], "idle");
        drop(owner); // exceptional exit still freezes elapsed
        assert_eq!(snapshot(&a)["state"], "interrupted");
        std::fs::rename(&b, &a).unwrap();
        assert_eq!(snapshot(&a)["state"], "idle");
    }
}
