//! Explicit CLI measurements only. Keep the bounded desktop history and its
//! opt-in gate independent. Input duration and number of trials are capped.
use super::*;
use serde_json::{Value, json};

pub(crate) struct Capture {
    token: Arc<()>,
    project: PathBuf,
    origin: Instant,
    groups: Groups,
    sent: BTreeMap<Stage, (usize, f64)>,
}

thread_local! {
    static CLI: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

pub(crate) type Shared = Arc<Mutex<Capture>>;
pub(crate) fn capture() -> Option<Shared> {
    CLI.with_borrow(Clone::clone)
}
pub(crate) fn attach(c: Option<Shared>) -> impl Drop {
    CLI.set(c);
    Guard
}
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        CLI.take();
    }
}

pub(crate) fn measure<T>(project: &Path, start: Instant, run: impl FnOnce() -> T) -> (T, Value) {
    let _guard = Guard;
    CLI.set(Some(Arc::new(Mutex::new(Capture {
        token: Arc::new(()),
        project: project.to_owned(),
        origin: start,
        groups: Groups::new(),
        sent: BTreeMap::new(),
    }))));
    let result = run();
    let guard = CLI.take().unwrap();
    let capture = guard.lock().unwrap();

    let first: Vec<_> = capture
        .groups
        .values()
        .map(|samples| samples.iter().find(|s| s.first).map(|s| s.ms))
        .collect();
    let report = Report::from_groups((capture.groups.clone(), false));
    let rows: Vec<_> = report
        .rows
        .into_iter()
        .zip(first)
        .map(|(row, ms)| {
            let mut value = json!(row);
            if row.event != "speech_audio_proxy" {
                value["firstRequestMs"] = json!(ms);
            }
            value
        })
        .collect();
    let requests: Vec<_> = capture
        .sent
        .iter()
        .map(|(stage, (count, ms))| json!({"event":stage.names().1,"count":count,"firstSentMs":ms}))
        .collect();
    (result, json!({"requests":requests, "successful":rows}))
}

pub(super) fn start() -> Option<Timer> {
    CLI.with_borrow(|capture| {
        let c = capture.as_ref()?.lock().ok()?;
        CURRENT.with_borrow(|ctx| {
            (ctx.as_ref()?.project == c.project)
                .then(|| Timer(Arc::downgrade(&c.token), Instant::now()))
        })
    })
}

pub(super) fn add(key: (Stage, Backend), token: Weak<()>, sample: Sample) {
    CLI.with_borrow_mut(|capture| {
        if let Some(c) = capture
            && let Ok(mut c) = c.lock()
            && token.ptr_eq(&Arc::downgrade(&c.token))
        {
            c.groups.entry(key).or_default().push_back(sample);
        }
    });
}

pub(crate) fn sent(request: &Request<'_>) {
    CLI.with_borrow_mut(|capture| {
        let Some(c) = capture else { return };
        let mut c = c.lock().unwrap();
        let origin = c.origin;
        let stage = match request {
            Request::Transcribe { .. } => Stage::Transcribe,
            Request::Vad { .. } => Stage::Vad,
            Request::Align { .. } => Stage::Align,
            Request::Punctuate { .. } => Stage::Punctuate,
        };
        c.sent
            .entry(stage)
            .or_insert_with(|| (0, origin.elapsed().as_secs_f64() * 1000.))
            .0 += 1;
    });
}
