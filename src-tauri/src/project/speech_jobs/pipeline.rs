//! One read-only preparation lane and one recognition may run ahead of the DB
//! owner. Only an explicit CLI trial can retain a second prepared window.
//! A single punctuation request can overlap the owner's alignment.
//! The coordinator is the only publisher. The FA lane updates only the live
//! activity indicator and reports results to the coordinator for validation.
use super::*;
use crate::{
    pcm_cache::{StreamingPcm, urgent},
    perf::{scope, timeline},
    speech::{SpeechResult, performance},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{Builder, JoinHandle},
};
use tempfile::NamedTempFile;

pub(super) fn enabled(profiles: &Profiles) -> bool {
    profiles.managed_native() && scope::current().map_or_else(pipeline_default, |t| t.pipeline)
}

struct Work<T> {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<T>>>,
}
impl<T: Send + 'static> Work<T> {
    fn start(
        store: &Store,
        profiles: &Profiles,
        name: &'static str,
        run: impl FnOnce(&Store, &Connection, &Profiles, &AtomicBool) -> Result<T> + Send + 'static,
    ) -> Option<Self> {
        let store = Store(store.0.clone());
        let profiles = profiles.clone();
        let trial = scope::current();
        let clock = timing::capture();
        let stats = performance::full::capture();
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let handle = Builder::new()
            .name(name.into())
            .spawn(move || {
                let _scope = trial.map(|t| scope::enter(t, false));
                let _clock = timing::attach(clock);
                let _stats = performance::full::attach(stats);
                let _timings = performance::enter(&store.0);
                profiles.bind_timings();
                let db = if name == "speech-align" {
                    store.connect(false)?
                } else {
                    Connection::open_with_flags(
                        &store.0,
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                    )?
                };
                if name != "speech-align" {
                    db.busy_timeout(Duration::from_millis(100))?;
                }
                run(&store, &db, &profiles, &cancelled)
            })
            .ok()?;
        Some(Self {
            stop,
            handle: Some(handle),
        })
    }
    fn wait(mut self) -> Result<T> {
        self.handle
            .take()
            .unwrap()
            .join()
            .map_err(|_| Error::new("SPEECH_WORKER", "并行语音任务中断。"))?
    }
}
impl<T> Drop for Work<T> {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.stop.store(true, Ordering::Release);
            let _ = handle.join();
        }
    }
}

struct Input {
    cut: Range<u64>,
    window: Range<u64>,
    audio: NamedTempFile,
    vad: Option<Worker>,
    revision: String,
}
struct Next {
    from: i64,
    profiles: Profiles,
    demand: read_ahead::Next,
    task: lookahead::Slot,
}
struct InFlight {
    chunk: Chunk,
    generation: i64,
    profiles: Profiles,
    task: Work<(Worker, SpeechResult, NamedTempFile, Range<u64>, String)>,
}
struct Punctuation {
    chunk: Chunk,
    model: String,
    generation: i64,
    task: Work<(Option<Worker>, punctuation::Draft)>,
}
#[derive(Default)]
pub(super) struct Pipeline {
    next: Option<Next>,
    asr: Option<InFlight>,
    punctuation: Option<Punctuation>,
    alignment: Option<Alignment>,
    proxy: Option<Arc<proxy::Proxy>>,
}

fn valid(db: &Connection, id: i64, generation: i64) -> bool {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM speech_chunks c WHERE id=?1 AND status IN ('queued','running')
           AND COALESCE((SELECT value FROM speech_generation WHERE id=1),0)=?2
           AND NOT EXISTS(SELECT 1 FROM speech_pauses p WHERE c.asset=p.asset AND c.stream=p.stream AND c.status='queued'))",
        params![id,generation], |r|r.get(0)).unwrap_or(false)
}

// Never sleep in a PCM read/cancel callback: another consumer may be
// waiting on the exact block owned by that decoder. Yield at stage boundaries
// only, after dropping the reader. A prolonged stall goes back to the normal
// queue; no DB transaction or media lock is held while the player buffers.
fn yield_to_jump(
    cache: &std::path::Path,
    db: &Connection,
    current: &Chunk,
    demand: &read_ahead::Next,
    stopped: impl Fn() -> bool,
    // While preparing C, B may still be frozen only in memory.
    precursor: Option<&read_ahead::Next>,
    admitting: bool,
) -> Result<()> {
    let mut span = None;
    let deadline = Instant::now() + Duration::from_millis(1800);
    loop {
        if stopped() || scope::cancelled() || !demand.is_current(db, current, precursor)? {
            return Err(cancelled());
        }
        let low = urgent(cache);
        if !low && (!admitting || read_ahead::next(db, current)?.as_ref() == Some(demand)) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Error::new(
                "SPEECH_BUFFERING",
                "缓冲尚未就绪，按常规队列处理。",
            ));
        }
        if span.is_none() {
            span = timeline::yield_to_jump();
        }
        std::thread::sleep(Duration::from_millis(if low { 8 } else { 30 }));
    }
}
impl Pipeline {
    pub(super) fn reset(&mut self) {
        self.proxy = None;
        self.asr = None;
        self.next = None;
    }

    // Only consume a previously computed result when this exact frozen job wins
    // the ordinary priority/lease query. No unclaimed result can change text.
    pub(super) fn take(
        &mut self,
        db: &Connection,
        asset: &Asset,
        chunk: &Chunk,
        profiles: &Profiles,
        worker: &mut Option<Worker>,
    ) -> Option<Result<SpeechResult>> {
        let flight = self.asr.take()?;
        let old = &flight.chunk;
        if old.id != chunk.id
            || old.asset != chunk.asset
            || old.stream != chunk.stream
            || old.source != chunk.source
            || old.start != chunk.start
            || old.end != chunk.end
            || flight.profiles != *profiles
            || !valid(db, chunk.id, flight.generation)
        {
            self.next = None;
            return None;
        }
        match flight.task.wait() {
            Ok((w, result, audio, window, key)) => {
                if !matches!(crate::pcm_cache::media_key(asset,chunk.stream),Ok(k)if k==key) {
                    self.next = None;
                    return Some(Err(Error::new(
                        "SPEECH_STALE_SOURCE",
                        "素材已改变，丢弃预备结果。",
                    )));
                }
                *worker = Some(w);
                self.retain(audio, chunk, window, key);
                Some(Ok(result))
            }
            Err(e) if e.code == "SPEECH_CANCELLED" => {
                self.next = None;
                None
            }
            Err(e) => {
                self.next = None;
                Some(Err(e))
            }
        }
    }

    pub(super) fn prepare(
        &mut self,
        store: &Store,
        db: &Connection,
        asset: &Asset,
        chunk: &Chunk,
        profiles: &Profiles,
        vad: &mut Option<Worker>,
    ) {
        let cache = crate::pcm_cache::directory(&store.0);
        if self.next.is_some()
            || !enabled(profiles)
            || !StreamingPcm::preview_next(&cache, asset, chunk.stream)
                .is_ok_and(|p| p.is_indexed())
        {
            return;
        }
        let Ok(Some(demand)) = read_ahead::required(db, chunk) else {
            return;
        };
        let Some(task) = lookahead::Slot::start(
            store,
            profiles,
            chunk.clone(),
            demand.clone(),
            asset.clone(),
            vad.take(),
        ) else {
            return;
        };
        self.next = Some(Next {
            from: chunk.id,
            profiles: profiles.clone(),
            demand,
            task,
        });
    }

    // After the preceding transcript has been committed, admit just one
    // additional ASR. The frozen row remains queued until its ordered turn.
    #[expect(
        clippy::too_many_arguments,
        reason = "keep the ordered stage and separate mutable worker leases explicit"
    )]
    pub(super) fn advance(
        &mut self,
        store: &Store,
        db: &Connection,
        asset: &Asset,
        chunk: &Chunk,
        profiles: &Profiles,
        vad: &mut Option<Worker>,
        asr: &mut Option<Worker>,
    ) {
        let Some(next) = self.next.take() else { return };
        if next.from != chunk.id || next.profiles != *profiles || self.asr.is_some() {
            return;
        }
        let Ok((input, chain)) = next.task.take() else {
            return;
        };
        *vad = input.vad;
        let demand = next.demand;
        let cache = crate::pcm_cache::directory(&store.0);
        let _admit = timeline::task(demand.id, chunk.stream, input.cut.clone(), "admit");
        if yield_to_jump(&cache, db, chunk, &demand, || false, None, true).is_err()
            || !matches!(source_key(asset),Ok(ref k) if *k==chunk.source)
        {
            return;
        }
        let mut b = Chunk {
            id: demand.id,
            start: demand.span.start,
            end: demand.span.end,
            ..chunk.clone()
        };
        if !matches!(crate::pcm_cache::media_key(asset,b.stream),Ok(k) if k==input.revision)
            || planning::freeze(db, &mut b, &input.cut, Some((chunk, &demand))).is_err()
        {
            return;
        }
        let queued = b.clone();
        let Some(mut worker) = asr.take() else { return };
        let generation = demand.generation;
        let Some(task) = Work::start(
            store,
            profiles,
            "speech-recognize",
            move |_, db, _, stop| {
                let cancel = || {
                    stop.load(Ordering::Acquire)
                        || scope::cancelled()
                        || !valid(db, queued.id, generation)
                };
                if cancel() {
                    return Err(cancelled());
                }
                let _job = timeline::task(
                    queued.id,
                    queued.stream,
                    queued.start..queued.end,
                    "recognize",
                );
                let window = input.window;
                let audio = input.audio;
                let samples = audio
                    .as_file()
                    .metadata()
                    .ok()
                    .map(|m| m.len().saturating_sub(44) / 2)
                    .unwrap_or(0);
                performance::handoff(audio.path(), samples);
                timeline::prepared(audio.path(), window.clone());
                let result = worker.recognize(
                    Request::Transcribe {
                        audio: audio.path(),
                        owned_start_ms: (queued.start - window.start) / 1000,
                        owned_end_ms: (queued.end - window.start) / 1000,
                    },
                    cancel,
                )?;
                Ok((worker, result, audio, window, input.revision))
            },
        ) else {
            return;
        };
        self.asr = Some(InFlight {
            chunk: b.clone(),
            generation,
            profiles: profiles.clone(),
            task,
        });
        // Only associate the second slot with a real owner after the
        // normal queue transaction created it, never by guessing the id.
        if let Some(chain) = chain {
            self.next = chain.handoff(db, &b, &demand, profiles);
        }
        self.prepare(store, db, asset, &b, profiles, vad);
    }

    pub(super) fn punctuate(
        &mut self,
        store: &Store,
        chunk: &Chunk,
        generation: i64,
        profiles: &Profiles,
        punc: &mut Option<Worker>,
    ) -> bool {
        let Some(profile) = &profiles.punctuate else {
            return false;
        };
        if !enabled(profiles) || self.punctuation.is_some() {
            return false;
        }
        let mut worker = punc.take();
        let c = chunk.clone();
        let Some(task) = Work::start(
            store,
            profiles,
            "speech-punctuation",
            move |store, db, profiles, stop| {
                let _job = timeline::task(c.id, c.stream, c.start..c.end, "punctuate");
                let draft = store.predict_punctuation(
                    db,
                    &c,
                    profiles,
                    &mut worker,
                    || stop.load(Ordering::Acquire) || scope::cancelled(),
                    false,
                )?;
                Ok((worker, draft))
            },
        ) else {
            return false;
        };
        self.punctuation = Some(Punctuation {
            chunk: chunk.clone(),
            model: profile.model.clone(),
            generation,
            task,
        });
        true
    }

    fn publish_punctuation(
        &mut self,
        store: &Store,
        db: &Connection,
        punc: &mut Option<Worker>,
        emit: &dyn Fn(SpeechEvent),
    ) -> Result<Vec<(Word, Word)>> {
        let Some(p) = self.punctuation.take() else {
            return Ok(vec![]);
        };
        let c = p.chunk;
        if !valid(db, c.id, p.generation) {
            return Ok(vec![]);
        }
        let action = p.task.wait().and_then(|(worker, draft)| {
            *punc = worker;
            let _job = timeline::task(c.id, c.stream, c.start..c.end, "punctuation_commit");
            timeline::purpose("punctuate");
            timeline::owners(&draft.words);
            store.apply_punctuation(db, &c, &p.model, draft, emit)
        });
        match action {
            Ok(updated) => Ok(updated),
            Err(e) if e.code == "PROJECT_BUSY" => Err(e),
            Err(e) => {
                *punc = None;
                db.execute("UPDATE speech_chunks SET status='failed',error=?2 WHERE id=?1 AND status='running'",params![c.id,e.message])?;
                Ok(vec![])
            }
        }
    }
}
fn cancelled() -> Error {
    Error::new("SPEECH_CANCELLED", "语音任务已取消。")
}

// Carry only the punctuation inserted by this coordinator, never an external
// edit. Letter boundaries, timings, ids and failures are unchanged.
pub(super) fn merge(replacement: &mut Refinement, changes: &[(Word, Word)]) {
    let (old, words) = replacement;
    let Some((_, updated)) = changes.iter().find(|(w, _)| w == old) else {
        return;
    };
    let pieces = pieces(&updated.text);
    if pieces.len() == words.len() && units(&old.text) == units(&updated.text) {
        for (w, text) in words.iter_mut().zip(pieces) {
            w.text = text;
        }
        *old = updated.clone();
    }
}

pub(super) type Feedback = Arc<dyn Fn(SpeechEvent) + Send + Sync>;
pub(super) struct AlignmentDraft {
    pub(super) pending: Vec<Word>,
    pub(super) replacements: Vec<Refinement>,
    pub(super) joined: Vec<[Refinement; 2]>,
    pub(super) issues: std::collections::HashMap<String, CueIssue>,
    pub(super) alignment_error: Option<Error>,
    pub(super) review: bool,
    pub(super) mixed_transcript: bool,
    pub(super) origin: i64,
}
struct Alignment {
    task: Work<(Option<Worker>, Option<AlignmentDraft>)>,
    chunk: Chunk,
    generation: i64,
    changes: Vec<(Word, Word)>,
    profile: crate::speech::Profile,
}

impl Pipeline {
    pub(super) fn retain(
        &mut self,
        audio: NamedTempFile,
        chunk: &Chunk,
        window: Range<u64>,
        key: String,
    ) {
        self.proxy = proxy::Proxy::load(audio.path(), chunk, window, key);
    }
    pub(super) fn align(
        &mut self,
        store: &Store,
        chunk: &Chunk,
        generation: i64,
        profiles: &Profiles,
        worker: &mut Option<Worker>,
        feedback: Option<Feedback>,
    ) -> bool {
        if !enabled(profiles)
            || self.alignment.is_some()
            || !chunk.cues.0.iter().all(|w| w.id.starts_with("speech:"))
        {
            return false;
        }
        let mut align = worker.take();
        let mut c = chunk.clone();
        let input = self.proxy.clone();
        let Some(task) = Work::start(
            store,
            profiles,
            "speech-align",
            move |store, db, profiles, stop| {
                let mut out = None;
                let _window = pcm_windows::scope();
                let _job = timeline::task(c.id, c.stream, c.start..c.end, "align");
                proxy::bind(input);
                let cache = crate::pcm_cache::directory(&store.0);
                store.speech_chunk(
                    db,
                    &cache,
                    &mut c,
                    profiles,
                    &mut None,
                    &mut None,
                    &mut align,
                    Some((&mut out, stop)),
                    &mut Pipeline::default(),
                    false,
                    &|event| {
                        if let Some(emit) = &feedback {
                            emit(event)
                        }
                    },
                )?;
                Ok((align, out))
            },
        ) else {
            return false;
        };
        self.alignment = Some(Alignment {
            task,
            chunk: chunk.clone(),
            generation,
            changes: vec![],
            profile: profiles.align.clone(),
        });
        true
    }

    pub(super) fn drain(
        &mut self,
        store: &Store,
        db: &Connection,
        kind: Option<&str>,
        punc: &mut Option<Worker>,
        alignment: &mut Option<Worker>,
        emit: &dyn Fn(SpeechEvent),
    ) -> Result<bool> {
        // Keep the original source-order tie break *at publication* only.
        // A bucket starting inside an older cue may cross the eventual cut.
        // Recognize the text now, but revalidate membership after refinement.
        let refine_first = self
            .alignment
            .as_ref()
            .zip(self.punctuation.as_ref())
            .is_some_and(|(a, p)| {
                a.chunk.asset == p.chunk.asset
                    && a.chunk.stream == p.chunk.stream
                    && a.chunk.source == p.chunk.source
                    && a.chunk.start < p.chunk.start
            });
        let finish_align = self.alignment.as_ref().is_some_and(|a| {
            !matches!(kind, Some("[]" | "null" | punctuation::CUES))
                || a.task.handle.as_ref().is_some_and(|h| h.is_finished())
                || (refine_first && kind == Some(punctuation::CUES))
        });
        if !refine_first
            && self.punctuation.as_ref().is_some_and(|p| {
                kind.is_none()
                    || kind == Some(punctuation::CUES)
                    || p.task.handle.as_ref().is_some_and(|h| h.is_finished())
                    || finish_align
            })
        {
            let changed = self.publish_punctuation(store, db, punc, emit)?;
            if let Some(a) = &mut self.alignment {
                a.changes.extend(changed);
            }
            return Ok(true);
        }
        if !finish_align {
            return Ok(false);
        }
        let a = self.alignment.take().unwrap();
        let chunk = &a.chunk;
        if !valid(db, chunk.id, a.generation) {
            return Ok(true);
        }
        let res = a.task.wait().and_then(|(worker, draft)| {
            *alignment = worker;
            if let Some(draft) = draft {
                let _commit = timeline::task(
                    chunk.id,
                    chunk.stream,
                    chunk.start..chunk.end,
                    "alignment_commit",
                );
                timeline::purpose("align");
                timeline::owners(&draft.pending);
                store.commit_alignment(chunk, &a.profile.model, draft, &a.changes, emit)?;
            }else if valid(db, chunk.id, a.generation)&&!scope::cancelled(){
                db.execute("UPDATE speech_chunks SET status='done',error=NULL WHERE id=?1 AND status='running'", [chunk.id])?;
            }
            Ok(())
        });
        match res {
            Ok(()) => {}
            Err(e) if e.code == "PROJECT_BUSY" => return Err(e),
            Err(e) => {
                *alignment = None;
                db.execute("UPDATE speech_chunks SET status='failed',error=?2 WHERE id=?1 AND status='running'",params![chunk.id,e.message])?;
            }
        }
        db.execute("DELETE FROM speech_priority WHERE chunk=?1 AND NOT EXISTS(SELECT 1 FROM speech_chunks WHERE id=?1 AND status='queued')",[chunk.id])?;
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn word(text: &str) -> Word {
        Word {
            id: "speech:1:0".into(),
            text: text.into(),
            start_us: 10,
            end_us: 900,
            character_timed: false,
        }
    }
    #[test]
    fn native_intel_uses_one_window_by_default_with_a_strict_off_switch() {
        use std::ffi::OsStr;
        assert!(pipeline_allowed(true, None, 8));
        assert!(pipeline_allowed(true, Some(OsStr::new("1")), 8));
        for option in [None, Some(OsStr::new("1"))] {
            assert!(!pipeline_allowed(false, option, 16));
            assert!(!pipeline_allowed(true, option, 7));
        }
        for option in ["0", "off", "true", "", "2"] {
            assert!(!pipeline_allowed(true, Some(OsStr::new(option)), 16));
        }
        assert_eq!(
            pipeline_default(),
            pipeline_allowed(
                native_intel_mac(),
                std::env::var_os("PODCAST_SPEECH_PIPELINE").as_deref(),
                std::thread::available_parallelism().map_or(0, |n| n.get()),
            )
        );
    }

    #[test]
    fn only_managed_native_with_detector_and_both_models_can_use_pipeline() {
        let trial = crate::perf::tests::trial();
        let profiles = Profiles::from_native(trial.route.clone());
        assert_eq!(enabled(&profiles), pipeline_default());
        let mut probe = crate::perf::tests::trial();
        probe.pipeline = true;
        let _scope = scope::enter(Arc::new(probe), false);
        assert!(enabled(&profiles));
        for missing in ["sensevoice", "align", "vad"] {
            let mut r = trial.route.clone();
            match missing {
                "sensevoice" => r.sensevoice = None,
                "align" => r.align = None,
                _ => r.vad = None,
            }
            assert!(!enabled(&Profiles::from_native(r)));
        }
        // A custom config cannot make itself managed by claiming a file name.
        for exe in ["python3", "podcast-speech"] {
            let item = serde_json::json!({"program":exe,"model":"test"});
            let p: Profiles = serde_json::from_value(serde_json::json!({
                "transcribe":item,"align":item,"vad":item,
            }))
            .unwrap();
            assert!(!enabled(&p));
        }
        let _old = scope::enter(Arc::new(trial), false);
        assert!(!enabled(&profiles));
    }

    #[test]
    fn rebases_only_the_coordinators_confirmed_marks_on_aligned_units() {
        let old = word("甲乙");
        let mut candidate = (old.clone(), vec![word("甲"), word("乙")]);
        candidate.1[1].start_us = 200;
        merge(&mut candidate, &[(old.clone(), word("甲丙。"))]);
        assert_eq!(candidate.0.text, "甲乙");
        let mut edited = old.clone();
        edited.end_us = 901;
        merge(&mut candidate, &[(edited, word("甲，乙。"))]);
        assert_eq!(candidate.0.text, "甲乙");
        merge(&mut candidate, &[(old, word("甲，乙。"))]);
        assert_eq!(candidate.1[0].text, "甲，");
        assert_eq!(candidate.1[1].text, "乙。");
        assert_eq!(candidate.1[1].start_us, 200);
    }

    #[test]
    fn queued_work_obeys_cancellation_pause_and_restore() {
        let db = Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        db.execute(
            "INSERT INTO speech_chunks VALUES(1,'s',0,0,1000,'r','[]','queued',NULL,NULL)",
            [],
        )
        .unwrap();
        assert!(valid(&db, 1, 0));
        db.execute("INSERT INTO speech_pauses VALUES('s',0)", [])
            .unwrap();
        assert!(!valid(&db, 1, 0));
        db.execute("UPDATE speech_chunks SET status='running'", [])
            .unwrap();
        assert!(valid(&db, 1, 0));
        db.execute("UPDATE speech_chunks SET status='cancelled'", [])
            .unwrap();
        assert!(!valid(&db, 1, 0));
        db.execute("UPDATE speech_chunks SET status='running'", [])
            .unwrap();
        db.execute("INSERT INTO speech_generation VALUES (1,1)", [])
            .unwrap();
        assert!(!valid(&db, 1, 0));
        assert!(valid(&db, 1, 1));
    }

    #[test]
    fn dropping_background_slot_cancels_and_joins_it() {
        let done = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let thread_done = done.clone();
        let stop = cancelled.clone();
        let work = Work {
            stop: cancelled,
            handle: Some(std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
                thread_done.store(true, Ordering::Release);
                Ok(())
            })),
        };
        drop(work);
        assert!(done.load(Ordering::Acquire));
    }
}

mod lookahead;
#[cfg(test)]
mod prep_relief;
