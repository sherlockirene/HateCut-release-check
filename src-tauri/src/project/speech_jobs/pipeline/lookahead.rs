//! One preparation worker at either depth. The experiment may use a VAD
//! cut for *read-only* calculation of its forward remainder, never to write
//! a future queue row. Its second slot holds at most one extra WAV.
use super::*;
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
};

pub(super) enum Slot {
    One(Work<Input>),
    Two(Chain),
}
pub(super) struct Chain {
    ready: Receiver<Input>,
    admitted: SyncSender<(Chunk, read_ahead::Next)>,
    // Drop the endpoints before joining. At most two inputs can be sent
    // without a fresh acknowledgement from the ordinary DB coordinator.
    _worker: Work<()>,
}
impl Slot {
    pub(super) fn start(
        store: &Store,
        profiles: &Profiles,
        current: Chunk,
        expected: read_ahead::Next,
        asset: Asset,
        mut detector: Option<Worker>,
    ) -> Option<Self> {
        let cache = crate::pcm_cache::directory(&store.0);
        if !scope::current().is_some_and(|t| t.windows == 2) {
            return Work::start(
                store,
                profiles,
                "speech-prepare",
                move |_, db, profiles, stop| {
                    let mut input = exact(
                        &cache,
                        db,
                        &asset,
                        &current,
                        &expected,
                        None,
                        profiles,
                        &mut detector,
                        stop,
                    )?;
                    input.vad = detector;
                    Ok(input)
                },
            )
            .map(Self::One);
        }
        let (tx, ready) = mpsc::sync_channel(2);
        let (admitted, ack) = mpsc::sync_channel(1);
        let worker = Work::start(
            store,
            profiles,
            "speech-prepare",
            move |_, db, profiles, stop| {
                let mut parent = current;
                let mut demand = expected;
                let mut input = exact(
                    &cache,
                    db,
                    &asset,
                    &parent,
                    &demand,
                    None,
                    profiles,
                    &mut detector,
                    stop,
                )?;
                loop {
                    let suffix = demand.suffix(&input.cut);
                    if suffix.is_none() {
                        input.vad = detector.take();
                    }
                    tx.send(input).map_err(|_| cancelled())?;
                    let Some(draft) = suffix else { return Ok(()) };
                    // No gate on the previous ASR result. Once B is sent,
                    // the same worker and VAD process may prepare C immediately.
                    input = exact(
                        &cache,
                        db,
                        &asset,
                        &parent,
                        &draft,
                        Some(&demand),
                        profiles,
                        &mut detector,
                        stop,
                    )?;
                    let (b, c) = loop {
                        if stop.load(Ordering::Acquire) || scope::cancelled() {
                            return Err(cancelled());
                        }
                        match ack.recv_timeout(Duration::from_millis(10)) {
                            Ok(accepted) => break accepted,
                            Err(RecvTimeoutError::Timeout) => continue,
                            Err(RecvTimeoutError::Disconnected) => return Err(cancelled()),
                        }
                    };
                    if !draft.matches_row(&c)
                        || !c.is_current(db, &b, None)?
                        || crate::pcm_cache::media_key(&asset, b.stream)? != input.revision
                    {
                        return Err(cancelled());
                    }
                    parent = b;
                    demand = c;
                }
            },
        )?;
        Some(Self::Two(Chain {
            ready,
            admitted,
            _worker: worker,
        }))
    }
    pub(super) fn take(self) -> Result<(Input, Option<Chain>)> {
        match self {
            Self::One(w) => Ok((w.wait()?, None)),
            Self::Two(chain) => {
                let input = chain.ready.recv().map_err(|_| cancelled())?;
                Ok((input, Some(chain)))
            }
        }
    }
}
impl Chain {
    pub(super) fn handoff(
        self,
        db: &Connection,
        b: &Chunk,
        parent: &read_ahead::Next,
        profiles: &Profiles,
    ) -> Option<Next> {
        let draft = parent.suffix(&(b.start..b.end))?;
        let demand = read_ahead::required(db, b).ok()??;
        if !draft.matches_row(&demand) {
            return None;
        }
        self.admitted.try_send((b.clone(), demand.clone())).ok()?;
        timeline::bind_window(draft.id, demand.id);
        Some(Next {
            from: b.id,
            profiles: profiles.clone(),
            demand,
            task: Slot::Two(self),
        })
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "preserve the distinct borrows for candidate, context and cancellation"
)]
fn exact(
    cache: &Path,
    db: &Connection,
    asset: &Asset,
    current: &Chunk,
    candidate: &read_ahead::Next,
    precursor: Option<&read_ahead::Next>,
    profiles: &Profiles,
    detector: &mut Option<Worker>,
    stop: &AtomicBool,
) -> Result<Input> {
    let check = std::cell::Cell::new(Instant::now());
    let cancel = || {
        if stop.load(Ordering::Acquire) || scope::cancelled() {
            return true;
        }
        if Instant::now() < check.get() {
            return false;
        }
        check.set(Instant::now() + Duration::from_millis(30));
        !candidate
            .is_current(db, current, precursor)
            .unwrap_or(false)
    };
    if cancel() || source_key(asset)? != current.source {
        return Err(cancelled());
    }
    let b = Chunk {
        id: candidate.id,
        start: candidate.span.start,
        end: candidate.span.end,
        ..current.clone()
    };
    let _job = timeline::task(b.id, b.stream, b.start..b.end, "prepare");
    let revision = crate::pcm_cache::media_key(asset, b.stream)?;
    let checkpoint = || {
        yield_to_jump(
            cache,
            db,
            current,
            candidate,
            || stop.load(Ordering::Acquire),
            precursor,
            false,
        )?;
        if crate::pcm_cache::media_key(asset, b.stream)? != revision {
            return Err(cancelled());
        }
        Ok(())
    };
    checkpoint()?;
    // Coalesce only the known detector search and guaranteed ASR
    // prefix. This retains the existing 6-block limit, including the
    // cold jump handoff; release the reader before any model call.
    let (first, last) = planning::track_bounds(asset, b.stream)?;
    if let Some(range) =
        read_ahead::window(candidate, first, last, profiles.transcribe.input_limit_us())
    {
        let pcm = StreamingPcm::preview_next(cache, asset, b.stream)?;
        if !pcm.is_indexed() {
            return Err(cancelled());
        }
        let a = wave::to_frame(range.start);
        let n = (wave::to_frame(range.end) - a) / 3 * 3;
        let _bg = scope::current().map(|t| scope::enter(t, true));
        let _ = pcm.warm_speech(a, a + n, cancel);
    }
    checkpoint()?;
    let (cut, window) = planning::probe(db, cache, asset, &b, profiles, detector, cancel)?;
    timeline::core(cut.clone());
    checkpoint()?;
    let audio = speech_audio(cache, asset, b.stream, window.clone(), cancel)?;
    if cancel() || source_key(asset)? != b.source {
        return Err(cancelled());
    }
    if crate::pcm_cache::media_key(asset, b.stream)? != revision {
        return Err(cancelled());
    }
    timeline::ready(b.stream, window.clone());
    Ok(Input {
        cut,
        window,
        audio,
        vad: None,
        revision,
    })
}
