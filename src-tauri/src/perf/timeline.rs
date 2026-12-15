//! Project-relative monotonic spans. The same origin is shared by the foreground
//! queue, the explicitly scoped read-ahead thread and a waveform scan. No text,
//! path, media identifier or wall-clock date is serializable here.
use super::*;
use crate::speech::Request;
use serde::Serialize;
use std::{ops::Range, path::PathBuf, sync::Mutex};

#[derive(Default, Clone, Serialize)]
struct Context {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    projected_from: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    owner_ids: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    purpose: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_start_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_end_us: Option<u64>,
}
impl Context {
    fn range(&mut self, r: Range<u64>) {
        self.source_start_us = Some(r.start);
        self.source_end_us = Some(r.end);
    }
}
thread_local! {
    // This is the temporary project's integer chunk id, never an asset name.
    static TASK: std::cell::RefCell<Context> = Default::default();
    static WAV: std::cell::RefCell<Option<(PathBuf, Range<u64>)>> = const {std::cell::RefCell::new(None)};
}

#[derive(Serialize)]
struct Event {
    lane: &'static str,
    label: &'static str,
    start_us: u64,
    end_us: u64,
    #[serde(flatten)]
    context: Context,
}

pub(crate) struct Trace {
    origin: std::sync::OnceLock<Instant>,
    events: Mutex<Vec<Event>>,
    aliases: Mutex<std::collections::BTreeMap<i64, i64>>,
}
impl Trace {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            origin: Default::default(),
            events: Default::default(),
            aliases: Default::default(),
        })
    }
    pub(super) fn begin(&self) -> Instant {
        *self.origin.get_or_init(Instant::now)
    }
    fn offset(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.begin()).as_micros() as u64
    }
    fn push(&self, event: Event) {
        self.events.lock().unwrap().push(event);
    }
    pub(super) fn stage(
        &self,
        lane: &'static str,
        label: &'static str,
        start: Instant,
        end: Instant,
        stream: Option<usize>,
    ) {
        self.push(Event {
            lane,
            label,
            start_us: self.offset(start),
            end_us: self.offset(end),
            context: Context {
                stream,
                ..Default::default()
            },
        });
    }
    #[cfg(all(test, unix))]
    pub(super) fn ready_count(&self) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.lane == "input_ready")
            .count()
    }
    pub(super) fn report(&self, first: Instant) -> Value {
        let mut events = self.events.lock().unwrap();
        let aliases = self.aliases.lock().unwrap();
        for e in events.iter_mut() {
            if let Some(draft) = e.context.id.filter(|v| *v < 0) {
                e.context.projected_from = Some(-draft);
                if let Some(&real) = aliases.get(&draft) {
                    e.context.id = Some(real);
                    for id in &mut e.context.owner_ids {
                        if *id == draft {
                            *id = real
                        }
                    }
                }
            }
        }
        events.sort_by_key(|e| (e.start_us, e.end_us));
        let total = events.iter().map(|e| e.end_us).max().unwrap_or(0);
        let (durations, overlaps) = measures(&events);
        json!({"union_us":durations,"overlap_us":overlaps,"total_us":total,"first_text_us":self.offset(first),"events":&*events,
            "origin":"create_project","clock":"monotonic_us","peaks":"sequential_tracks",
            "first_request_includes_pending_initialization":true})
    }
}

// Called only after the waveform thread and queue have joined. The events are
// sorted by start time; an enclosing job is never added to its child calls.
fn union(events: &[Event], lanes: &[&str]) -> u64 {
    let (mut sum, mut end) = (0, 0);
    for e in events.iter().filter(|e| lanes.contains(&e.lane)) {
        sum += e.end_us.saturating_sub(e.start_us.max(end));
        end = end.max(e.end_us);
    }
    sum
}
fn measures(events: &[Event]) -> (Value, Value) {
    let lanes = [
        "asr",
        "vad",
        "align",
        "punctuate",
        "wav",
        "pcm",
        "prefetch",
        "waveform",
        "setup",
        "queue",
        "spawn",
    ];
    let mut durations = json!({});
    let mut overlaps = json!({});
    for lane in lanes {
        durations[lane] = json!(union(events, &[lane]));
    }
    for (a, b) in [
        ("asr", "vad"),
        ("asr", "align"),
        ("asr", "punctuate"),
        ("vad", "align"),
        ("vad", "punctuate"),
        ("align", "punctuate"),
        ("asr", "prefetch"),
        ("waveform", "queue"),
        ("waveform", "asr"),
        ("waveform", "wav"),
    ] {
        let intersection = union(events, &[a]) + union(events, &[b]) - union(events, &[a, b]);
        overlaps[format!("{a} + {b}")] = json!(intersection);
    }
    let triple = union(events, &["asr", "align", "punctuate"])
        + union(events, &["asr"])
        + union(events, &["align"])
        + union(events, &["punctuate"])
        - union(events, &["asr", "align"])
        - union(events, &["asr", "punctuate"])
        - union(events, &["align", "punctuate"]);
    overlaps["asr + align + punctuate"] = json!(triple);
    (durations, overlaps)
}

fn active() -> Option<Arc<Trace>> {
    scope::trace()
}

pub(crate) struct Span {
    trace: Arc<Trace>,
    event: Option<Event>,
    previous: Option<Context>,
}
impl Drop for Span {
    fn drop(&mut self) {
        let Some(mut event) = self.event.take() else {
            return;
        };
        event.end_us = self.trace.offset(Instant::now());
        if let Some(previous) = self.previous.take() {
            event.context = TASK.replace(previous);
        }
        self.trace.push(event);
    }
}
fn span(lane: &'static str, label: &'static str) -> Option<Span> {
    let trace = active()?;
    let start_us = trace.offset(Instant::now());
    let event = Event {
        lane,
        label,
        start_us,
        end_us: start_us,
        context: TASK.with_borrow(Clone::clone),
    };
    Some(Span {
        trace,
        event: Some(event),
        previous: None,
    })
}
pub(crate) fn task(id: i64, stream: usize, range: Range<u64>, label: &'static str) -> Option<Span> {
    let mut guard = span("job", label)?;
    let mut context = Context {
        id: Some(id),
        owner_ids: if matches!(
            label,
            "asr" | "lookahead" | "prepare" | "recognize" | "admit"
        ) {
            vec![id]
        } else {
            vec![]
        },
        purpose: Some(match label {
            "prepare" | "recognize" | "lookahead" | "admit" => "asr",
            _ => label,
        }),
        stream: Some(stream),
        ..Default::default()
    };
    context.range(range);
    guard.previous = Some(TASK.replace(context));
    Some(guard)
}
pub(crate) fn core(range: Range<u64>) {
    if active().is_some() {
        let mut current = TASK.with_borrow(Clone::clone);
        current.range(range);
        TASK.set(current);
    }
}
pub(crate) fn audio(
    lane: &'static str,
    label: &'static str,
    stream: usize,
    range: Range<u64>,
) -> Option<Span> {
    let mut guard = span(lane, label)?;
    let context = &mut guard.event.as_mut().unwrap().context;
    context.stream = Some(stream);
    context.range(range);
    Some(guard)
}
pub(crate) fn owners(words: &[crate::media::Word]) {
    if active().is_none() {
        return;
    }
    TASK.with_borrow_mut(|c| {
        c.owner_ids.clear();
        for word in words {
            if let Some(id) = word
                .id
                .strip_prefix("speech:")
                .and_then(|s| s.split(':').next()?.parse::<i64>().ok())
                && !c.owner_ids.contains(&id)
            {
                c.owner_ids.push(id);
            }
        }
    });
}

pub(crate) fn purpose(label: &'static str) {
    if active().is_some() {
        TASK.with_borrow_mut(|c| c.purpose = Some(label));
    }
}

pub(crate) fn bind_window(provisional: i64, id: i64) {
    if let Some(t) = active() {
        t.aliases.lock().unwrap().insert(provisional, id);
    }
}

pub(crate) fn seek_status(s: &mut Option<Span>, miss: bool) {
    if let Some(event) = s.as_mut().and_then(|s| s.event.as_mut()) {
        event.context.purpose = Some(if miss { "miss" } else { "hit" });
    }
}

pub(crate) fn yield_to_jump() -> Option<Span> {
    span("priority", "yield_to_jump")
}
pub(crate) fn marker(label: &'static str) {
    if let Some(mut m) = span("publish", label) {
        let mut event = m.event.take().unwrap();
        event.end_us = event.start_us;
        m.trace.push(event);
    }
}
pub(crate) fn reused(span: &mut Option<Span>) {
    if let Some(span) = span {
        span.event.as_mut().unwrap().label = "slice_asr";
    }
}
pub(crate) fn ready(stream: usize, window: Range<u64>) {
    if let Some(mut slot) = audio("input_ready", "asr", stream, window) {
        let mut event = slot.event.take().unwrap();
        event.end_us = event.start_us;
        slot.trace.push(event);
    }
}

pub(crate) fn prepared(path: &Path, range: Range<u64>) {
    if active().is_some() {
        WAV.set(Some((path.to_owned(), range)));
    }
}
pub(crate) fn spawn(op: &str) -> Option<Span> {
    let label = match op {
        "transcribe" => "asr",
        "align" => "align",
        "punctuate" => "punctuate",
        "vad" => "vad",
        _ => return None,
    };
    span("spawn", label)
}
pub(crate) fn request(req: &Request<'_>, first: bool) -> Option<Span> {
    let (lane, audio) = match req {
        Request::Transcribe { audio, .. } => ("asr", Some(*audio)),
        Request::Vad { audio } => ("vad", Some(*audio)),
        Request::Align { audio, .. } => ("align", Some(*audio)),
        Request::Punctuate { .. } => ("punctuate", None),
    };
    let mut guard = span(lane, if first { "first" } else { "warm" })?;
    if let Some(path) = audio {
        let c = &mut guard.event.as_mut().unwrap().context;
        c.source_start_us = None;
        c.source_end_us = None;
        WAV.with_borrow(|wav| {
            if let Some((last, range)) = wav
                && last == path
            {
                c.range(range.clone());
            }
        });
    }
    Some(guard)
}
pub(super) fn saved(at: Instant) {
    if let Some(trace) = active() {
        let t = trace.offset(at);
        trace.push(Event {
            lane: "commit",
            label: "saved",
            start_us: t,
            end_us: t,
            context: TASK.with_borrow(Clone::clone),
        });
    }
}

pub(super) fn waves(store: &Store, asset: &crate::media::Asset, trace: &Trace) -> Result<()> {
    // Same ordering as SharedSourceEditor and the same track_waveform command,
    // one serial waveform lane. There is no fake playback or second ASR stream.
    for track in &asset.media.tracks {
        scope::check()?;
        let start = Instant::now();
        let result = store.track_waveform(asset, track.stream_index);
        trace.stage(
            "waveform",
            if result.is_ok() { "peaks" } else { "failed" },
            start,
            Instant::now(),
            Some(track.stream_index),
        );
        result?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_are_opt_in_bounded_to_the_trial_not_the_desktop_ring() {
        assert!(task(99, 0, 0..1, "asr").is_none());
        let mut t = super::super::tests::trial();
        let trace = Trace::new();
        t.timeline = Some(trace.clone());
        let trial = Arc::new(t);
        trace.begin();
        let first;
        {
            let _guard = scope::enter(trial.clone(), false);
            let _job = task(41, 2, 0..25_000_000, "asr");
            core(0..20_000_000);
            let path = Path::new("private-path.wav");
            prepared(path, 0..21_500_000);
            for i in 0..257 {
                drop(request(&Request::Vad { audio: path }, i == 0));
            }
            let t = trial.clone();
            std::thread::spawn(move || {
                assert!(audio("prefetch", "decode_publish", 2, 0..1).is_none());
                let _guard = scope::enter(t, true);
                let _job = task(42, 2, 20_000_000..42_000_000, "lookahead");
                let _pcm = audio("prefetch", "decode_publish", 2, 24_000_000..44_000_000);
            })
            .join()
            .unwrap();
            first = Instant::now();
            saved(first);
        }
        assert!(spawn("transcribe").is_none());
        let t = trace.report(first);
        let events = t["events"].as_array().unwrap();
        assert_eq!(events.iter().filter(|e| e["lane"] == "vad").count(), 257);
        assert!(
            events
                .windows(2)
                .all(|w| w[0]["start_us"].as_u64() <= w[1]["start_us"].as_u64())
        );
        let lane = |name: &str| events.iter().find(|e| e["lane"] == name).unwrap();
        assert_eq!(lane("vad")["source_end_us"], 21_500_000);
        assert_eq!(lane("commit")["source_end_us"], 20_000_000);
        assert_eq!(lane("commit")["start_us"], t["first_text_us"]);
        assert_eq!(lane("prefetch")["id"], 42);
        assert_eq!(lane("commit")["id"], 41);
        assert!(lane("prefetch")["end_us"].as_u64() <= t["first_text_us"].as_u64());
        assert!(!t.to_string().contains("private-"));
    }

    #[test]
    fn overlaps_use_interval_unions_not_sums_or_parent_envelopes() {
        let trace = Trace::new();
        let start = trace.begin();
        for (lane, s, e) in [
            ("queue", 0, 120),
            ("asr", 10, 60),
            ("asr", 50, 80),
            ("prefetch", 30, 90),
            ("waveform", 0, 40),
            ("align", 90, 110),
        ] {
            trace.stage(
                lane,
                "test",
                start + Duration::from_micros(s),
                start + Duration::from_micros(e),
                None,
            );
        }
        let report = trace.report(start);
        assert_eq!(report["total_us"], 120);
        assert_eq!(report["union_us"]["asr"], 70);
        assert_eq!(report["overlap_us"]["asr + prefetch"], 50);
        assert_eq!(report["overlap_us"]["asr + align"], 0);
        assert_eq!(report["overlap_us"]["waveform + queue"], 40);
    }

    #[test]
    fn no_previous_proxy_range_is_inferred_for_an_unknown_request() {
        let mut trial = super::super::tests::trial();
        let trace = Trace::new();
        trial.timeline = Some(trace.clone());
        let _guard = scope::enter(Arc::new(trial), false);
        let start = trace.begin();
        {
            let _job = task(1, 0, 0..15, "asr");
            prepared(Path::new("private-a.wav"), 0..13);
            drop(request(
                &Request::Vad {
                    audio: Path::new("private-b.wav"),
                },
                true,
            ));
        }
        let report = trace.report(start);
        let event = report["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["lane"] == "vad")
            .unwrap();
        assert!(event.get("source_start_us").is_none());
        assert!(!report.to_string().contains("private-"));
    }
}
#[cfg(test)]
mod pipeline_tests {
    use super::*;
    #[test]
    fn track_real_owners_and_ready_point_not_receiver_slot() {
        let mut t = super::super::tests::trial();
        let trace = Trace::new();
        t.timeline = Some(trace.clone());
        let trial = Arc::new(t);
        let _guard = scope::enter(trial, false);
        let start = trace.begin();
        {
            let _job = task(52, 0, 0..10, "punctuate");
            let word = |id: &str| crate::media::Word {
                id: id.to_owned(),
                text: "secret".into(),
                start_us: 0,
                end_us: 1,
                character_timed: false,
            };
            owners(&[
                word("speech:4:1:speech:3"),
                word("speech:4:1"),
                word("speech:8:1"),
                word("other"),
            ]);
            drop(request(&Request::Punctuate { text: "secret" }, false));
            {
                let _job = task(8, 0, 0..10, "prepare");
                ready(0, 0..11);
            }
        }
        let summary = trace.report(start);
        let e = summary["events"].as_array().unwrap();
        let p = e.iter().find(|v| v["lane"] == "punctuate").unwrap();
        assert_eq!(p["owner_ids"], json!([4, 8]));
        assert_eq!(p["id"], 52);
        let r = e.iter().find(|v| v["lane"] == "input_ready").unwrap();
        assert_eq!(r["start_us"], r["end_us"]);
        assert_eq!(r["owner_ids"], json!([8]));
        assert!(!summary.to_string().contains("secret"));
    }
}
