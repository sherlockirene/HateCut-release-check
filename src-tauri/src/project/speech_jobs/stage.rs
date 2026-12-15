//! Prepare the selected input, call the appropriate worker and assemble its result.
//! Deferred alignment returns a draft; inline stages use writeback to publish.
use super::{
    ALIGNMENT_CONTEXT_US, AlignmentInterval, Asset, Chunk, Connection, CueIssue, Error,
    OptionalExtension, Profiles, Range, Refinement, Request, Result, SpeechEvent, Store, Worker,
    alignment, cue_context, instance, joined_neighbors, params, pipeline, planning, read_ahead,
    refine_cue, same_alignment_windows, seams, source_key, speech_audio, timing, transcription,
    units,
};
#[cfg(feature = "editor-test-timing")]
use std::time::Instant;

pub(super) fn with_alignment_activity<T>(
    db: &Connection,
    chunk: &Chunk,
    intervals: &[AlignmentInterval],
    emit: &dyn Fn(SpeechEvent),
    run: impl FnOnce() -> Result<T>,
) -> Result<T> {
    db.execute(
        "INSERT INTO speech_alignment_activity (chunk,intervals) VALUES (?1,?2)
        ON CONFLICT(chunk) DO UPDATE SET intervals=excluded.intervals",
        params![chunk.id, serde_json::to_string(intervals)?],
    )?;
    emit(SpeechEvent::AlignStarted {
        chunk: chunk.id,
        asset_id: chunk.asset.clone(),
        stream: chunk.stream,
        intervals: intervals.to_vec(),
    });
    let result = run();
    emit(SpeechEvent::AlignFinished {
        chunk: chunk.id,
        asset_id: chunk.asset.clone(),
        stream: chunk.stream,
        success: result.is_ok(),
    });
    let cleanup = db.execute(
        "DELETE FROM speech_alignment_activity WHERE chunk=?1",
        [chunk.id],
    );
    match result {
        Ok(output) => {
            cleanup?;
            Ok(output)
        }
        Err(error) => Err(error),
    }
}

impl Store {
    #[expect(
        clippy::too_many_arguments,
        reason = "one scheduled stage owns distinct model leases and its completion callback"
    )]
    pub(super) fn speech_chunk(
        &self,
        db: &Connection,
        cache: &std::path::Path,
        chunk: &mut Chunk,
        profiles: &Profiles,
        vad: &mut Option<Worker>,
        asr: &mut Option<Worker>,
        alignment: &mut Option<Worker>,
        deferred: Option<(
            &mut Option<pipeline::AlignmentDraft>,
            &std::sync::atomic::AtomicBool,
        )>,
        pipe: &mut pipeline::Pipeline,
        allow_pipeline: bool,
        emit: &dyn Fn(SpeechEvent),
    ) -> Result<bool> {
        let asset = self.asset(&chunk.asset)?;
        if source_key(&asset)? != chunk.source {
            return Err(Error::new(
                "SPEECH_STALE_SOURCE",
                "源素材已改变，请重新登记。",
            ));
        }
        let chunk_id = chunk.id;
        let stopped = deferred.as_ref().map(|(_, stop)| *stop);
        let cancelled = || {
            stopped.is_some_and(|s| s.load(std::sync::atomic::Ordering::Acquire))
                || crate::perf::scope::cancelled()
                || db
                    .query_row(
                        "SELECT status!='running' FROM speech_chunks WHERE id=?1",
                        [chunk_id],
                        |row| row.get::<_, bool>(0),
                    )
                    .unwrap_or(true)
        };
        let transcribing = chunk.cues.0.is_empty();
        let annotate = transcribing
            && db.query_row(
                "SELECT cues='null' FROM speech_chunks WHERE id=?1",
                [chunk.id],
                |row| row.get::<_, bool>(0),
            )?;
        let alignment_document = if transcribing {
            None
        } else {
            Some(Self::read_track_document(db, &asset.id, chunk.stream)?)
        };
        let resolved = db
            .prepare("SELECT cue FROM speech_review_decisions WHERE chunk=?1")?
            .query_map([chunk.id], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<std::collections::HashSet<_>, _>>()?;
        let pending = alignment_document
            .as_ref()
            .map_or_else(Vec::new, |document| {
                alignment::pending(&chunk.cues.0, &document.words, &resolved)
            });
        if !transcribing {
            crate::perf::timeline::owners(&pending);
        }
        if !transcribing && pending.is_empty() {
            if deferred.is_none() {
                db.execute("UPDATE speech_chunks SET status='done',error=NULL WHERE id=?1 AND status='running'", [chunk.id])?;
            }
            return Ok(false);
        }
        let origin = asset.media.start_us.unwrap_or(0);
        let version = if transcribing && !annotate {
            db.query_row(
                "SELECT version FROM speech_asr_windows WHERE chunk=?1",
                [chunk.id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
        } else {
            0
        };
        let planned = version != 0;
        let (core, window) = match version {
            0 => (chunk.start..chunk.end, chunk.start..chunk.end),
            1 => plan_transcription(db, cache, &asset, chunk, cancelled)?,
            2 | 3 => planning::prepare(
                db,
                cache,
                &asset,
                chunk,
                version == 3,
                profiles,
                vad,
                cancelled,
            )?,
            _ => return Err(Error::new("SPEECH_CONFIG", "转写分段版本不受支持。")),
        };
        crate::perf::timeline::core(core.clone());
        let start = origin.saturating_add(window.start as i64);
        let end = origin.saturating_add(window.end as i64);
        let owned =
            origin.saturating_add(core.start as i64)..origin.saturating_add(core.end as i64);
        let window_audio = || -> Result<_> {
            #[cfg(feature = "editor-test-timing")]
            let proxy_started = Instant::now();
            let audio = speech_audio(cache, &asset, chunk.stream, window.clone(), cancelled)?;
            #[cfg(feature = "editor-test-timing")]
            crate::test_timing::record(
                &self.0,
                "speech_audio_proxy",
                proxy_started.elapsed().as_secs_f64() * 1000.0,
                None,
            );
            Ok(audio)
        };
        if transcribing {
            let parallel = allow_pipeline && version >= 2 && pipeline::enabled(profiles);
            let ahead = if parallel {
                pipe.take(db, &asset, chunk, profiles, asr)
            } else {
                pipe.reset();
                None
            };
            #[cfg(feature = "editor-test-timing")]
            let inference_started;
            let result = if let Some(result) = ahead {
                #[cfg(feature = "editor-test-timing")]
                {
                    inference_started = Instant::now();
                }
                result?
            } else {
                let revision = parallel
                    .then(|| crate::pcm_cache::media_key(&asset, chunk.stream).ok())
                    .flatten();
                let audio = window_audio()?;
                crate::perf::timeline::ready(chunk.stream, window.clone());
                #[cfg(feature = "editor-test-timing")]
                {
                    inference_started = Instant::now();
                }
                let worker = instance(asr, &profiles.transcribe)?;
                if parallel {
                    pipe.prepare(self, db, &asset, chunk, profiles, vad);
                    // Start loading the one alignment model during the first ASR.
                    // No input is sent until a real cue has been published.
                    if alignment.is_none()
                        && !asset.aligned_streams.contains(&chunk.stream)
                        && !crate::pcm_cache::urgent(cache)
                    {
                        let _ = instance(alignment, &profiles.align);
                    }
                }
                let mut recognize = || {
                    worker.recognize_for(
                        annotate,
                        Request::Transcribe {
                            audio: audio.path(),
                            owned_start_ms: owned.start.saturating_sub(start) as u64 / 1000,
                            owned_end_ms: owned.end.saturating_sub(start) as u64 / 1000,
                        },
                        cancelled,
                    )
                };
                let answer =
                    if !parallel && version == 2 && asset.aligned_streams.contains(&chunk.stream) {
                        read_ahead::overlap(
                            &self.0,
                            cache,
                            &asset,
                            chunk,
                            profiles.transcribe.input_limit_us(),
                            recognize,
                        )?
                    } else {
                        recognize()?
                    };
                if let Some(revision) = revision {
                    pipe.retain(audio, chunk, window.clone(), revision);
                }
                answer
            };
            let output = transcription::assemble(
                result,
                chunk,
                &profiles.transcribe.model,
                start..end,
                owned,
                planned,
                annotate,
            )?;
            #[cfg(feature = "editor-test-timing")]
            crate::test_timing::record(
                &self.0,
                "speech_inference",
                inference_started.elapsed().as_secs_f64() * 1000.0,
                None,
            );
            let changed = self
                .commit_transcription(chunk, profiles, output, version, window, annotate, emit)?;
            if parallel {
                pipe.advance(self, db, &asset, chunk, profiles, vad, asr);
            }
            return Ok(changed);
        }
        let mut review = false;
        let original_words = &alignment_document.as_ref().unwrap().words;
        let track = asset.track(chunk.stream)?;
        let track_start = track.start_us.unwrap_or(origin).max(origin);
        let media_end = asset
            .media
            .duration_us
            .map_or(i64::MAX, |duration| origin.saturating_add(duration));
        let track_end = track.duration_us.map_or(media_end, |duration| {
            track_start.saturating_add(duration).min(media_end)
        });
        let track_bounds = track_start..track_end;
        let cues = &pending;
        let mut batch = alignment::Batch::default();
        // One alignment call per chunk. Match tokens in order, then verify each cue independently.
        let letters: Vec<_> = cues
            .iter()
            .filter_map(|cue| units(&cue.text))
            .flatten()
            .collect();
        let mixed_transcript = cues.iter().any(|cue| units(&cue.text).is_none());
        // Mixed chunks use only the per-cue audio windows below.
        let audio = if !letters.is_empty() && !mixed_transcript {
            Some(window_audio()?)
        } else {
            None
        };
        #[cfg(feature = "editor-test-timing")]
        let inference_started = Instant::now();
        if let Some(audio) = audio {
            let intervals: Vec<_> = cues
                .iter()
                .map(|cue| AlignmentInterval {
                    start_us: cue.start_us.saturating_sub(origin).max(chunk.start as i64) as u64,
                    end_us: cue.end_us.saturating_sub(origin).min(chunk.end as i64) as u64,
                })
                .collect();
            if cancelled() {
                return Ok(false);
            }
            let bootstrap = !pipeline::enabled(profiles)
                && profiles.punctuate.is_none()
                && alignment.is_none()
                && asset.aligned_streams.contains(&chunk.stream);
            let mut align = || {
                instance(alignment, &profiles.align).and_then(|worker| {
                    with_alignment_activity(db, chunk, &intervals, emit, || {
                        worker.infer(
                            Request::Align {
                                audio: audio.path(),
                                units: &letters,
                            },
                            cancelled,
                        )
                    })
                })
            };
            // Without punctuation the first alignment is the first chance to
            // warm B after publishing A. No FA input or cut is guessed here.
            let alignment_result = if bootstrap {
                read_ahead::overlap(
                    &self.0,
                    cache,
                    &asset,
                    chunk,
                    profiles.transcribe.input_limit_us(),
                    align,
                )
            } else {
                align()
            };
            batch.verify(
                cues,
                letters.len(),
                &alignment_result?,
                original_words,
                start..end,
                &track_bounds,
            );
        }
        let alignment::Batch {
            mut replacements,
            mut issues,
        } = batch;
        let mut alignment_error = None;
        let mut joined = Vec::<[Refinement; 2]>::new();
        if replacements.len() != cues.len() {
            let mut recovered = Vec::new();
            for cue in cues
                .iter()
                .filter(|cue| !replacements.iter().any(|(matched, _)| matched.id == cue.id))
            {
                if cancelled() {
                    return Ok(false);
                }
                if joined.iter().flatten().any(|(item, _)| item.id == cue.id) {
                    continue;
                }
                let Some(letters) = units(&cue.text) else {
                    issues.insert(cue.id.clone(), CueIssue::UnsupportedText);
                    continue;
                };
                let local = cue.start_us.max(start)..cue.end_us.min(end);
                if local.is_empty() {
                    issues.insert(
                        cue.id.clone(),
                        CueIssue::TimeBounds("这句没有可供对齐的有效音频。".into()),
                    );
                    continue;
                }
                let mut infer = |window: Range<i64>| -> Result<_> {
                    let source_time = |time: i64| time.saturating_sub(origin).max(0) as u64;
                    let audio = speech_audio(
                        cache,
                        &asset,
                        chunk.stream,
                        source_time(window.start)..source_time(window.end),
                        cancelled,
                    )?;
                    let worker = instance(alignment, &profiles.align)?;
                    let interval = [AlignmentInterval {
                        start_us: source_time(local.start),
                        end_us: source_time(local.end),
                    }];
                    let items = with_alignment_activity(db, chunk, &interval, emit, || {
                        worker.infer(
                            Request::Align {
                                audio: audio.path(),
                                units: &letters,
                            },
                            cancelled,
                        )
                    })?;
                    Ok(refine_cue(
                        cue,
                        &items,
                        window.start,
                        window.start,
                        window.end,
                    ))
                };
                let original_issue = issues.remove(&cue.id);
                let result = if cues.len() == 1
                    && local == (start..end)
                    && let Some(issue) = original_issue
                {
                    Ok(Err(issue))
                } else {
                    infer(local.clone())
                };
                let result = match result {
                    Ok(Err(issue @ CueIssue::BeforeInput(1))) => {
                        let available = cue_context(cue, original_words, &track_bounds);
                        let window = |padding| {
                            cue.start_us.saturating_sub(padding).max(available.start)
                                ..cue.end_us.saturating_add(padding).min(available.end)
                        };
                        let narrower = window(160_000);
                        let wider = window(400_000);
                        if narrower != local && narrower != wider && !cancelled() {
                            match infer(narrower) {
                                Ok(Ok(first)) if !cancelled() => match infer(wider) {
                                    Ok(Ok(second))
                                        if same_alignment_windows(cue, &first, &second) =>
                                    {
                                        Ok(Ok(first))
                                    }
                                    Err(error) => Err(error),
                                    _ => Ok(Err(issue)),
                                },
                                Err(error) => Err(error),
                                _ => Ok(Err(issue)),
                            }
                        } else {
                            Ok(Err(issue))
                        }
                    }
                    Ok(Err(issue @ CueIssue::OutsideWindow { .. })) => {
                        let bounds = cue_context(cue, original_words, &track_bounds);
                        let expanded = cue
                            .start_us
                            .saturating_sub(ALIGNMENT_CONTEXT_US)
                            .max(bounds.start)
                            ..cue
                                .end_us
                                .saturating_add(ALIGNMENT_CONTEXT_US)
                                .min(bounds.end);
                        if !cancelled()
                            && expanded.start <= local.start
                            && expanded.end >= local.end
                            && expanded != local
                        {
                            infer(expanded)
                        } else {
                            Ok(Err(issue))
                        }
                    }
                    other => other,
                };
                match result {
                    Ok(Ok(words)) => recovered.push((cue.clone(), words)),
                    Ok(Err(issue)) => {
                        issues.insert(cue.id.clone(), issue);
                        if let Some(pair) = joined_neighbors(cue, &issues[&cue.id], original_words)
                        {
                            let [left, right] = pair;
                            if !joined
                                .iter()
                                .flatten()
                                .any(|(item, _)| item.id == left.id || item.id == right.id)
                                && let (Some(mut joint_units), Some(right_units)) =
                                    (units(&left.text), units(&right.text))
                                && !cancelled()
                            {
                                let split = joint_units.len();
                                joint_units.extend(right_units);
                                let outer_start =
                                    cue_context(left, original_words, &track_bounds).start;
                                let outer_end =
                                    cue_context(right, original_words, &track_bounds).end;
                                let window_start = left
                                    .start_us
                                    .saturating_sub(ALIGNMENT_CONTEXT_US)
                                    .max(outer_start);
                                let window_end = right
                                    .end_us
                                    .saturating_add(ALIGNMENT_CONTEXT_US)
                                    .min(outer_end);
                                let source_time =
                                    |time: i64| time.saturating_sub(origin).max(0) as u64;
                                let pair_audio = speech_audio(
                                    cache,
                                    &asset,
                                    chunk.stream,
                                    source_time(window_start)..source_time(window_end),
                                    cancelled,
                                )?;
                                let worker = instance(alignment, &profiles.align)?;
                                let intervals = [AlignmentInterval {
                                    start_us: source_time(left.start_us),
                                    end_us: source_time(right.end_us),
                                }];
                                let items =
                                    with_alignment_activity(db, chunk, &intervals, emit, || {
                                        worker.infer(
                                            Request::Align {
                                                audio: pair_audio.path(),
                                                units: &joint_units,
                                            },
                                            cancelled,
                                        )
                                    })?;
                                if items.len() == joint_units.len()
                                    && let Ok(first) = refine_cue(
                                        left,
                                        &items[..split],
                                        window_start,
                                        window_start,
                                        window_end,
                                    )
                                    && let Ok(second) = refine_cue(
                                        right,
                                        &items[split..],
                                        window_start,
                                        first.last().unwrap().end_us,
                                        window_end,
                                    )
                                {
                                    joined.push([(left.clone(), first), (right.clone(), second)]);
                                }
                            }
                        }
                    }
                    Err(error) => {
                        alignment_error = Some(error);
                        *alignment = None;
                        break;
                    }
                }
            }
            replacements.extend(recovered);
            replacements.retain(|(cue, _)| {
                !joined
                    .iter()
                    .flatten()
                    .any(|(member, _)| member.id == cue.id)
            });
            if replacements.is_empty()
                && joined.is_empty()
                && let Some(error) = alignment_error.take()
            {
                return Err(error);
            }
            review = cues.iter().any(|cue| {
                !replacements.iter().any(|(word, _)| word.id == cue.id)
                    && !joined.iter().flatten().any(|(word, _)| word.id == cue.id)
            });
        }
        #[cfg(feature = "editor-test-timing")]
        crate::test_timing::record(
            &self.0,
            "speech_inference",
            inference_started.elapsed().as_secs_f64() * 1000.0,
            None,
        );
        if cancelled() {
            return Ok(false);
        }
        let draft = pipeline::AlignmentDraft {
            pending,
            replacements,
            joined,
            issues,
            alignment_error,
            review,
            mixed_transcript,
            origin,
        };
        if let Some((out, _)) = deferred {
            *out = Some(draft);
            return Ok(false);
        }
        self.commit_alignment(chunk, &profiles.align.model, draft, &[], emit)
    }
}

fn plan_transcription(
    db: &Connection,
    cache: &std::path::Path,
    asset: &Asset,
    chunk: &Chunk,
    cancelled: impl Fn() -> bool,
) -> Result<(Range<u64>, Range<u64>)> {
    let adjacent = |edge: u64| -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM speech_chunks c JOIN speech_asr_windows w ON w.chunk=c.id
             WHERE c.asset=?1 AND c.stream=?2 AND c.source=?3 AND c.id!=?4
             AND c.status!='superseded' AND w.version=1 AND (c.start_us=?5 OR c.end_us=?5))",
            params![
                chunk.asset,
                chunk.stream as i64,
                chunk.source,
                chunk.id,
                edge as i64
            ],
            |row| row.get(0),
        )?)
    };
    let origin = asset.media.start_us.unwrap_or(0);
    let track = asset.track(chunk.stream)?;
    let track_start = track
        .start_us
        .unwrap_or(origin)
        .saturating_sub(origin)
        .max(0) as u64;
    let media_end = asset.media.duration_us.unwrap_or(0).max(0) as u64;
    let track_end = track
        .duration_us
        .and_then(|duration| u64::try_from(duration).ok())
        .map_or(media_end, |duration| {
            track_start.saturating_add(duration).min(media_end)
        });
    let probe = |edge: u64| -> Result<seams::Boundary> {
        if !adjacent(edge)? {
            return Ok(seams::Boundary {
                at_us: edge,
                context_us: 0,
            });
        }
        let from = edge.saturating_sub(seams::PROBE_US);
        let to = edge.saturating_add(seams::PROBE_US);
        if from < track_start || to > track_end {
            return Ok(seams::boundary(edge, &[]));
        }
        let audio = speech_audio(cache, asset, chunk.stream, from..to, &cancelled)?;
        let _elapsed = timing::stage(timing::Stage::Vad);
        let bytes = std::fs::read(audio.path())
            .map_err(|error| Error::new("SPEECH_IO", error.to_string()))?;
        let frames = (16_000 * seams::FRAME_US / 1_000_000) as usize;
        let rms = bytes[44..]
            .chunks_exact(frames * 2)
            .map(|frame| {
                let energy = frame
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|s| {
                        let value = i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0;
                        value * value
                    })
                    .sum::<f32>();
                (energy / frames as f32).sqrt()
            })
            .collect::<Vec<_>>();
        Ok(seams::boundary(edge, &rms))
    };
    let left = probe(chunk.start)?;
    let right = probe(chunk.end)?;
    let core = left.at_us..right.at_us;
    let window = left.at_us.saturating_sub(left.context_us).max(track_start)
        ..right.at_us.saturating_add(right.context_us).min(track_end);
    Ok((core, window))
}
