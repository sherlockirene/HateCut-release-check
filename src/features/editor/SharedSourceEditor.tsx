import { useEditorMediaImport } from "./media/useEditorMediaImport";
import { useEditorWaveforms } from "./media/useEditorWaveforms";
import { useProjectAssetInventory } from "./media/useProjectAssetInventory";
import { useNativePlaybackCache } from "./playback/useNativePlaybackCache";
import { useSourceTrackDocument } from "./media/useSourceTrackDocument";
import { useSourceAudition } from "./media/useSourceAudition";
import { mapAuditionPosition, useNativePlaybackSession } from "./playback/useNativePlaybackSession";
import { useRetainedPlayback } from "./useRetainedPlayback";
import { useProjectAudio, useProjectExit } from "./sessions/useProjectExit";
import { speechTrackState } from "../manuscript/speech/speechTrackState";
import ProjectSnapshots from "./sessions/ProjectSnapshots";
import { ProjectCliActivity } from "./activity/ProjectCliActivity";
import { projectCueAlignment, speechTrackKey } from "../manuscript/speech/cueAlignment";
import { alignmentWordRanges } from "../manuscript/speech/alignmentRanges";
import ImportPage from "../projects/import/ImportPage";
import {
  addEditorTrackMark, editSourceWave, setEditorPrimaryTrack, writeEditorTrackStructure, type SourceWaveAction,
} from "../../platform/nativeEditorMedia";
import { saveVersionedTimelineEdit } from "./sessions/saveVersionedTimelineEdit";
import { commitManuscriptEdit, prepareTextDelete, type DesktopTimelineCommand } from "../../platform/nativeManuscript";
import { rebaseMainPosition } from "../manuscript/document/manuscriptChanges";
import { useMainDocument } from "../manuscript/document/useMainDocument";
import type { SpeechIssueAccess, SpeechIssueFilter, SpeechIssueTarget } from "../manuscript/speech/SpeechIssues";
import { useSpeechJobs } from "../manuscript/speech/useSpeechJobs";
import { copyEditorHandoff } from "../../platform/nativeEditorHandoff";
import { isProjectTestTimingEnabled, recordProjectTestTiming } from "../../platform/nativeEditorDiagnostics";
import { readPlaybackWave } from "../../platform/nativePlayback";
import { chooseWavExport, exportSourceWave, exportTimelineWav } from "../../platform/nativeWavExport";
import { readSpeechIssuePage, readSpeechReviewDetail, resolveSpeechReview } from "../../platform/nativeSpeechReview";
import { writeLiveProject } from "../../platform/nativeLiveProjects";
import type { LiveDemo } from "../../platform/liveDemo";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import App from "./App";
import ProjectOpening from "./sessions/ProjectOpening";
import { localEditorLayout } from "./workspace/editorLayout";
import AgentDebugMenu, { showDebugMenu } from "./activity/AgentDebugMenu";
import LiveReview from "./sessions/LiveReview";
import type { ImportedMedia } from "../projects/import/importMedia";
import type { SavedEdit } from "../../platform/projects";
import type { PendingTextDelete, SourceTrack, TextDeleteSlice, WaveActions, WaveEdit, WaveRange } from "../../shared/multitrack";
import { projectError } from "../projects/projectError";
import { sourceIntervalInSequence, mainTextTarget, mainTimelineRows, projectMainSequence } from "../../shared/mainSequence";
import { arrangeWaveform, fileName, projectTrack, rebaseAuditionPosition, type MediaAsset } from "../../shared/multitrack";

// Companion to the Rust editor-test-timing feature. Never probe sidecar files
// in an ordinary dev or packaged build. Independent of desktop capture.
const testTiming = import.meta.env.DEV && import.meta.env.VITE_PODCAST_TEST_TIMING === "1";

type PairedSource = { stream: number; media: ImportedMedia; edit: () => SavedEdit | undefined; save(edit: SavedEdit): void; error: string; saveStatus: string };

export default function SharedSourceEditor({ path, onHome, paired, projectTitle, liveDemo }: { liveDemo?: LiveDemo; path: string; onHome: () => void; paired?: PairedSource; projectTitle?: string }) {
  const audio = useProjectAudio(path);
  const speech = useSpeechJobs(path, audio.key, async ({ revision, change }) => {
    if (paired) return;
    await refreshMainDocument(revision, change).catch((failure) => {
      if (isCurrentProject()) setSyncError(projectError(failure));
    });
  });
  const exit = useProjectExit(path, audio, speech.prepared, onHome);
  const [assets, setAssets] = useState<MediaAsset[]>([]);
  const [retainPlayback, setRetainPlayback] = useState(false);
  const playbackCache = useRetainedPlayback(path, audio.key, retainPlayback, assets);
  const mainMode = paired === undefined;
  const { mainDocument, latestMainDocument, isCurrentProject, refreshMainDocument } = useMainDocument(path, {
    onAudioChange(previous, next) {
      if (!playback.current) setCursor((position) => rebaseMainPosition(position, previous, next));
    },
    beginTiming: () => testTiming && measureTiming.current ? performance.now() : undefined,
    onPublished: (started, revision) => tracePaint("desktop_main_refresh_paint", started, revision),
  });
  const measureTiming = useRef(false);
  const [selection, setSelection] = useState<{ id: string; stream: number }>();
  const [error, setError] = useState("");
  const latestWave = useRef<WaveEdit | undefined>(undefined);
  const {
    cursor, setCursor, originalPosition, playing, preparing, auditionAudioRevision, cacheOriginal, caching,
    retry, playbackFailed, setPlaybackFailed, playback, stop, dispose: disposePlayback, play: startPlayback,
  } = useNativePlaybackSession(latestMainDocument, latestWave, setError);
  const [syncError, setSyncError] = useState("");
  const [busy, setBusy] = useState(false);
  const deleteRequests = useRef(new Map<string, PendingTextDelete>());
  const [pendingDeletes, setPendingDeletes] = useState<PendingTextDelete[]>([]);
  const [deleteError, setDeleteError] = useState("");
  useEffect(() => {
    const active = deleteRequests.current;
    return () => active.clear();
  }, [path]);
  const protectPlayback = speech.protectPlayback;
  const latestProtection = useRef(protectPlayback);
  latestProtection.current = protectPlayback;
  useEffect(() => {
    if (!preparing) return;
    latestProtection.current();
    const timer = window.setInterval(() => latestProtection.current(), 750);
    return () => window.clearInterval(timer);
  }, [preparing, path]);

  const [waveState, setWaveState] = useState<{ id: string; value: WaveEdit }>();
  const [range, setRange] = useState<WaveRange>();
  const [status, setStatus] = useState("");
  const [queueNotice, setQueueNotice] = useState("");
  useEffect(() => {
    if (!queueNotice) return;
    const timer = window.setTimeout(() => setQueueNotice(""), 3500);
    return () => window.clearTimeout(timer);
  }, [queueNotice]);
  const loadSpeechIssues = useCallback<SpeechIssueAccess["load"]>((filter, offset) =>
    readSpeechIssuePage(path, filter, offset), [path]);
  const loadSpeechReview = useCallback<NonNullable<SpeechIssueAccess["detail"]>>((key) =>
    readSpeechReviewDetail(path, key), [path]);
  const asset = assets.find((item) => item.id === selection?.id) ?? assets[0];
  const stream = selection?.id === asset?.id ? selection?.stream : paired?.stream ?? asset?.media.primaryStreamIndex;
  const sourceDuration = useMemo(() => asset?.media.durationUs ?? (
    asset?.media.tracks.reduce((end, track) => Math.max(end, (track.startUs ?? 0) - (asset.media.startUs ?? 0) + (track.durationUs ?? 0)), 0) ?? 0
  ), [asset]);

  useEffect(() => {
    if (!testTiming) return;
    let active = true;
    measureTiming.current = false;
    void isProjectTestTimingEnabled(path).then((enabled) => {
      if (active) measureTiming.current = enabled;
    }).catch(() => {});
    return () => { active = false; };
  }, [path]);

  function traceTiming(event: string, durationMs: number, revision?: number) {
    if (testTiming && measureTiming.current) void recordProjectTestTiming(path, event, durationMs, revision).catch(() => {});
  }

  function tracePaint(event: string, start: number, revision?: number) {
    if (testTiming && measureTiming.current) requestAnimationFrame(() => {
      requestAnimationFrame(() => traceTiming(event, performance.now() - start, revision));
    });
  }

  useEffect(() => () => disposePlayback(), [path]);

  const { change, review, assetReadError } = useProjectAssetInventory(path, setAssets, setRetainPlayback);

  const assetId = mainMode ? undefined : asset?.id;
  const wave = waveState?.id === assetId ? waveState?.value : undefined;
  const duration = mainMode ? (mainDocument ? Math.round(mainDocument.timeline.sampleCount * 1_000_000 / mainDocument.timeline.sampleRate) : 0)
    : wave ? Math.round(wave.sampleCount * 1_000_000 / wave.sampleRate) : sourceDuration;

  useEffect(() => {
    if (!mainMode) return;
    let active = true;
    let timer: number | undefined;
    async function sync() {
      try {
        await refreshMainDocument(undefined, change);
        if (active) setSyncError("");
      } catch (failure) {
        if (active) {
          setSyncError(projectError(failure));
          timer = window.setTimeout(() => void sync(), 1000);
        }
      }
    }
    void sync();
    return () => { active = false; window.clearTimeout(timer); };
  }, [path, mainMode, change]);

  useEffect(() => {
    if (!assetId || paired || !sourceDuration) return;
    let active = true;
    void readPlaybackWave(path, assetId).then((value) => {
      if (active) setWaveState((previous) => previous?.id === assetId && previous.value.revision > value.revision
        ? previous : { id: assetId, value });
    }).catch((failure: unknown) => { if (active) setError(projectError(failure)); });
    return () => { active = false; };
  }, [path, assetId, change, paired?.media, sourceDuration]);

  useEffect(() => {
    stop();
    setRange(undefined);
    setCursor(0);
    setPlaybackFailed(false);
  }, [path, assetId, mainMode]);

  useEffect(() => {
    const previous = latestWave.current;
    latestWave.current = wave;
    setRange(undefined);
    if (!playback.current && previous && wave) {
      setCursor((position) => Math.min(mapAuditionPosition(position, previous, wave), duration));
    }
  }, [assetId, wave, duration]);

  const projectRevision = mainMode ? mainDocument?.revision : wave && review ? Math.max(wave.revision, review.revision) : wave?.revision ?? review?.revision;
  const audioRevision = (mainMode ? mainDocument?.audioRevision : wave?.audioRevision) ?? projectRevision;
  const { cacheLine, refreshCacheCoverage } = useNativePlaybackCache({
    path, assetId, stream, primaryStream: asset?.media.primaryStreamIndex, audioRevision,
    wave, latestWave, duration, mainMode, timeline: mainDocument?.timeline, cacheOriginal, caching,
  });

  const { waveforms, waveformLoading } = useEditorWaveforms(
    path, audio.key, assets, mainMode, assetId, mainDocument?.timeline,
  );
  const aligned = stream !== undefined && !!asset?.alignedStreams.includes(stream);
  const { document, acceptTrackWrite } = useSourceTrackDocument(path, assetId, stream, aligned, change, setError);

  async function act(run: () => Promise<void>, timingEvent?: string) {
    setError("");
    setBusy(true);
    if (testTiming && measureTiming.current && timingEvent) tracePaint(timingEvent, performance.now());
    try { await run(); return true; }
    catch (failure) { setError(projectError(failure)); return false; }
    finally { setBusy(false); }
  }

  const { audition, previewSource, clearSourceAudition } = useSourceAudition(path, stop);
  const { addingMedia, addMedia, closeImport, submitMedia, importProject, importSubtitle } = useEditorMediaImport({
    path, mainMode, refreshMainDocument, setAssets, setStatus, run: act,
    enqueue: (assetId, stream) => speech.control({ assetId, stream }, "enqueue"),
    onPairedAssetAdded(added) {
      if (!paired) return;
      stop();
      setCursor(0);
      setSelection({ id: added.id, stream: added.media.primaryStreamIndex });
    },
  });

  useEffect(() => {
    const active = playback.current;
    if (!active?.main || !mainDocument || active.main.audioRevision === mainDocument.audioRevision) return;
    const position = rebaseMainPosition(active.positionUs, active.main.timeline, mainDocument.timeline);
    if (position >= duration) { stop(); setCursor(duration); return; }
    void play(position, stream, false, true);
  }, [mainDocument, duration, stream]);

  function play(position?: number, requested = stream, original = false, switchingMain = false) {
    return startPlayback({
      path, stream, asset, duration, sourceDuration, projectRevision, audioRevision, mainMode, paired: Boolean(paired),
      wave, refreshMainDocument, focusSpeechAt, protectPlayback, testTiming, traceTiming,
      focusSource: (target, position) => speech.focus(target, position),
      onWaveRefresh: (id, value) => setWaveState(previous => previous?.id === id && previous.value.revision > value.revision
        ? previous : { id, value }),
      onCacheActivity: refreshCacheCoverage,
      clearAudition: () => { if (audition) clearSourceAudition(); },
    }, position, requested, original, switchingMain);
  }

  const projection = useMemo(() => projectTrack(asset, document, wave), [asset, document, wave]);
  const mainWorkspace = useMemo(() => projectMainSequence(mainDocument, assets), [mainDocument, assets]);
  const timeline = mainDocument?.timeline;
  const pausedTrackKeys = speech.jobs.filter((job) => speechTrackState(job).paused).map(speechTrackKey).join("\n");
  const pausedSpeechTracks = useMemo(() => new Set(pausedTrackKeys.split("\n")), [pausedTrackKeys]);
  const pendingWords = mainWorkspace.speech?.untimed ?? mainDocument?.words;
  const cueAlignment = useMemo(() => {
    const ranges = alignmentWordRanges(mainDocument, assets, speech.active);
    const starts = new Set(ranges.map(({ first }) => first));
    const ends = new Set(ranges.map(({ last }) => last));
    const active = new Set<string>();
    let inside = false;
    if (ranges.length) {
      const candidates = speech.active.some(a => a.includeAligned) ? mainDocument?.words : pendingWords;
      for (const { id } of candidates ?? []) {
        if (starts.has(id)) inside = true;
        if (inside) active.add(id);
        if (ends.has(id)) inside = false;
      }
    }
    return projectCueAlignment(mainDocument, assets, speech.issues, active, pausedSpeechTracks, pendingWords);
  }, [mainDocument, assets, speech.active, speech.issues, pausedSpeechTracks, pendingWords]);
  const sequenceRows = useMemo(() => timeline ? mainTimelineRows(timeline, assets, waveforms) : [], [timeline, assets, waveforms]);
  // Insertion is a drag operation, not part of each background transcript update.
  const insertionBoundaries = useMemo(() => {
    let cache: number[] | undefined;
    return () => cache ??= Array.from(new Set([
      0, timeline?.sampleCount ?? 0,
      ...(timeline?.clips.flatMap((clip) => [clip.timelineStartFrame, clip.timelineEndFrame]) ?? []),
      ...(mainDocument?.words.flatMap((word) => [word.startFrame, word.endFrame]) ?? []),
    ])).sort((a, b) => a - b);
  }, [timeline, mainDocument?.words]);
  const mainWords = useMemo(() => mainWorkspace.speech ?? new Map(mainDocument?.words.map((word) => [word.id, word])), [mainDocument, mainWorkspace.speech]);
  const rawPeaks = assetId ? waveforms[assetId] : undefined;
  const renderedPeaks = useMemo(() => rawPeaks && wave
    ? Object.fromEntries(Object.entries(rawPeaks).map(([stream, peaks]) => [
        stream, arrangeWaveform(peaks, sourceDuration / 1_000_000,
          wave.kept.map((span) => ({ start: span.start / wave.sampleRate, end: span.end / wave.sampleRate }))),
      ]))
    : rawPeaks, [rawPeaks, sourceDuration, wave]);

  const removedWords = useMemo(() => {
    const removed = new Set<string>();
    for (const [id, placement] of projection.placements) if (placement.removed) removed.add(id);
    return removed;
  }, [projection.placements]);

  const sourceToTimeline = useCallback((seconds: number) => {
    if (!wave) return Math.round(seconds * 1_000_000);
    const frame = Math.round(seconds * wave.sampleRate);
    return Math.round(rebaseAuditionPosition(frame, undefined, wave.kept) * 1_000_000 / wave.sampleRate);
  }, [wave]);

  const waveActions: WaveActions | undefined = wave && assetId ? {
    revision: wave.revision, range, canUndo: wave.canUndo, canRedo: wave.canRedo, busy,
    status: queueNotice || status || `已保存 · 音频版本 ${audioRevision ?? wave.revision}${wave.mutes.length ? ` · ${wave.mutes.length} 处静音` : ""}`,
    select: setRange, removedWords,
    deleteWords: document && stream !== undefined && stream === asset?.media.primaryStreamIndex ? (ids) => {
      const chosen = new Set(ids);
      const selection = document.words.flatMap((word, index) => chosen.has(`track-word-${index}`) ? [word.id] : []);
      editWave({ op: "delete_words", stream, ids: selection });
    } : undefined,
    moveWords: document && stream === asset?.media.primaryStreamIndex ? (ids, before, chapter) => {
      const selected = ids.map((id) => projection.placements.get(id)).filter((entry) => entry && !entry.removed);
      const first = selected[0];
      const last = selected[selected.length - 1];
      if (!first || !last) return;
      const after = projection.workspace.order[projection.workspace.order.indexOf(ids[ids.length - 1]) + 1];
      const endUs = chapter ? projection.placements.get(after)?.start ?? duration : last.end;
      const beforeUs = before ? projection.placements.get(before)?.start : duration;
      if (beforeUs !== undefined && first.start < endUs) editWave({ op: "move", startUs: first.start, endUs, beforeUs });
    } : undefined,
    remove: () => { if (range) editWave({ op: "delete", ...waveBounds(range) }); },
    mute: (target, keepStreams) => { if (range) editWave({ op: "mute", ...waveBounds(range), stream: target, keepStreams }); },
    undo: () => editWave({ op: "undo" }),
    redo: () => editWave({ op: "redo" }),
    export: () => void act(async () => {
      const output = await chooseWavExport(`${fileName(asset?.path ?? "剪辑").replace(/\.[^.]+$/, "")}-剪后.wav`);
      if (!output) return;
      setStatus("正在导出 WAV…");
      try {
        await exportSourceWave(path, assetId, wave.revision, output);
        setStatus("已导出 WAV");
      } catch (failure) { setStatus(""); throw failure; }
    }),
  } : undefined;

  function editWave(action: SourceWaveAction) {
    if (!wave || !assetId || busy) return;
    setStatus("");
    void act(async () => {
      const value = await editSourceWave(path, assetId, wave.revision, action);
      setWaveState({ id: assetId, value });
      if (!playback.current && range && (action.op === "delete" || action.op === "mute")) {
        setCursor(Math.max(0, Math.round((range.start - 1) * 1_000_000)));
      }
    });
  }

  async function commitMain(command: DesktopTimelineCommand) {
    if (!mainDocument) throw new Error("主序列尚未加载。");
    const committed = await saveVersionedTimelineEdit({ path, revision: mainDocument.revision, command },
      (retrying) => setStatus(retrying ? "另一项编辑正在保存，正在重试…" : ""));
    await refreshMainDocument(command.op === "restore_delete" ? committed.revision : undefined);
    setRange(undefined);
  }

  function editMain(command: DesktopTimelineCommand) {
    if (!mainDocument || busy) return;
    return act(() => commitMain(command), "desktop_edit_feedback_paint");
  }

  function travelMain(op: "undo" | "redo") {
    if (!mainDocument || busy) return;
    void act(async () => {
      const saved = await commitManuscriptEdit(path, "timeline_history", { revision: mainDocument.revision, forward: op === "redo" });
      try { await refreshMainDocument(saved.revision, saved.change); }
      catch { throw new Error("编辑已保存，剪辑稿正在等待同步。"); }
      setRange(undefined);
    }, "desktop_history_feedback_paint");
  }

  function cancelTextDelete(key: string) {
    const request = deleteRequests.current.get(key);
    if (request && !request.committing) {
      deleteRequests.current.delete(key);
      setPendingDeletes([...deleteRequests.current.values()]);
    }
  }

  async function deleteText(selection: TextDeleteSlice[]) {
    const key = JSON.stringify(selection);
    const requests = deleteRequests.current;
    if (requests.has(key)) return;
    const request: PendingTextDelete = {
      key, anchor: selection[0].id, committing: false, selection,
      text: selection.map(({ text, from, to }) => text.slice(from, to)).join("").slice(0, 48),
    };
    requests.set(key, request);
    setPendingDeletes([...requests.values()]);
    setDeleteError("");
    try {
      const started = testTiming && measureTiming.current ? performance.now() : undefined;
      const targets = selection.map((slice) => {
        const word = mainWords.get(slice.id);
        return { ...slice, clipId: word?.clipId, wordId: word?.wordId };
      });
      const plan = await prepareTextDelete(path, targets);
      if (started !== undefined) traceTiming("desktop_delete_prepare", performance.now() - started);
      if (requests.get(key) !== request) return;
      request.committing = true;
      setPendingDeletes([...requests.values()]);
      const commitStarted = testTiming && measureTiming.current ? performance.now() : undefined;
      const result = await commitManuscriptEdit(path, "apply_text_delete", { plan });
      if (commitStarted !== undefined) traceTiming("desktop_delete_commit", performance.now() - commitStarted, result.revision);
      if (requests.get(key) === request) {
        try { await refreshMainDocument(result.revision, result.change); }
        catch { throw new Error("删除已保存，剪辑稿正在等待同步。"); }
        if (started !== undefined) tracePaint("desktop_delete_result_paint", started, result.revision);
      }
    } catch (failure) {
      if (requests.get(key) === request) setDeleteError(projectError(failure));
    } finally {
      if (requests.get(key) === request) {
        requests.delete(key);
        setPendingDeletes([...requests.values()]);
      }
    }
  }

  const mainActions: WaveActions | undefined = mainDocument ? {
    revision: mainDocument.revision, range, busy, status: queueNotice || status || `主序列 · 音频版本 ${audioRevision ?? mainDocument.revision}`,
    canUndo: Boolean(mainDocument.desktopCanUndo), canRedo: Boolean(mainDocument.desktopCanRedo),
    select: setRange, deleteText: (selection) => void deleteText(selection), pendingDeletes, deleteError, cancelDelete: cancelTextDelete,
    mute: () => {}, undo: () => travelMain("undo"), redo: () => travelMain("redo"),
    remove: () => {
      if (!range) return;
      const frame = (time: number) => Math.round(time * mainDocument.timeline.sampleRate);
      editMain({ op: "delete_ranges", ranges: [{ start: frame(range.start), end: frame(range.end) }] });
    },
    restoreMove: (id) => commitMain({ op: "restore_move", moveId: id }),
    restoreDelete: (id, selection) => commitMain({ op: "restore_delete", deleteId: id, selection }),
    moveWords: (ids, before, chapter) => {
      const first = mainWords.get(ids[0]);
      const last = mainWords.get(ids[ids.length - 1]);
      if (!first || !last) return;
      const next = mainDocument.words[mainDocument.words.findIndex((word) => word.id === last.id) + 1];
      return editMain({ op: "move_range", start: first.startFrame,
        end: chapter ? next?.startFrame ?? mainDocument.timeline.sampleCount : last.endFrame,
        before: (before ? mainWords.get(before)?.startFrame : undefined) ?? mainDocument.timeline.sampleCount });
    },
    export: () => void act(async () => {
      const output = await chooseWavExport("主序列.wav");
      if (output) await exportTimelineWav(path, mainDocument.revision, output);
    }),
  } : undefined;

  function focusSpeechAt(next: number) {
    if (mainMode && timeline) {
      const frame = Math.floor(next * timeline.sampleRate / 1_000_000);
      const clip = timeline.clips.find((item) => frame >= item.timelineStartFrame && frame < item.timelineEndFrame);
      const item = assets.find((item) => item.id === clip?.sourceId);
      if (clip && item) speech.focus({ assetId: item.id, stream: clip.stream ?? item.media.primaryStreamIndex },
        ((clip.sourceStartFrame ?? 0) + frame - clip.timelineStartFrame) * 1_000_000 / timeline.sampleRate);
    } else if (asset && stream !== undefined) {
      const source = wave ? (rebaseAuditionPosition(Math.round(next * wave.sampleRate / 1_000_000), wave.kept, undefined) * 1_000_000 / wave.sampleRate) : next;
      speech.focus({ assetId: asset.id, stream }, source);
    }
  }

  function seek(position: number) {
    const next = Math.max(0, Math.min(duration, Math.round(position * 1_000_000)));
    focusSpeechAt(next);
    if ((playback.current || playbackFailed) && next < duration) {
      const original = playback.current?.original ?? retry.current?.original ?? false;
      const sourcePosition = original ? mapAuditionPosition(next, wave, undefined) : next;
      void play(sourcePosition, stream, original);
    } else { stop(); setCursor(next); }
  }

  const issuePosition = useCallback((filter: SpeechIssueFilter, issue: SpeechIssueTarget) => {
    const item = assets.find(({ id }) => id === filter.assetId);
    if (!item) return undefined;
    if (mainMode) return timeline && sourceIntervalInSequence(timeline, item, filter.stream, issue.startUs, issue.endUs);
    if (assetId === filter.assetId && stream === filter.stream) return sourceToTimeline(issue.startUs / 1_000_000) / 1_000_000;
    return undefined;
  }, [assets, mainMode, timeline, assetId, stream, sourceToTimeline]);

  const speechIssues: SpeechIssueAccess = {
    load: loadSpeechIssues,
    position: issuePosition,
    detail: loadSpeechReview,
    resolve: async (request) => {
      await resolveSpeechReview(path, request);
      if (request.decision !== "keep") void refreshMainDocument().catch(() => {});
    },
    canLocate: (filter, issue) => issuePosition(filter, issue) !== undefined,
    locate: (filter, issue) => {
      const position = issuePosition(filter, issue);
      if (position === undefined) return false;
      seek(position);
      return true;
    },
    listen: (filter, issue) => {
      const item = assets.find(({ id }) => id === filter.assetId);
      if (item) void previewSource(item, filter.stream, issue);
    },
    audition: audition?.issue ? audition : undefined,
    stopListening: () => { if (audition?.issue) clearSourceAudition(); },
  };

  const sourceTrack: SourceTrack = {
    name: mainMode ? "主序列" : asset ? fileName(asset.path).replace(/\.[^.]+$/, "") : fileName(path).replace(/\.(sqlite3?|db)$/i, ""),
    track: stream ?? -1, tracks: mainMode ? [] : asset?.media.tracks ?? [], primary: mainMode ? undefined : asset?.media.primaryStreamIndex,
    sequenceOnly: mainMode,
    cuePositionsUs: mainMode ? undefined : projection.placements,
    originalPosition,
    waveforms: renderedPeaks,
    cache: cacheLine,
    auditionVersion: auditionAudioRevision !== undefined && audioRevision !== undefined && auditionAudioRevision !== audioRevision
      ? { playing: auditionAudioRevision, current: audioRevision } : undefined,
    retryPlayback: playbackFailed ? () => {
      const request = retry.current;
      if (request) void play(request.position, request.stream, request.original);
    } : undefined,
    position: cursor / 1_000_000, duration: duration / 1_000_000, playing, preparing, error: error || syncError,
    play: (position) => void play(position === undefined ? undefined : sourceToTimeline(position)),
    playSource: mainMode ? undefined : (position) => void play(Math.round(position * 1_000_000), stream, true),
    seekSource: (position) => {
      if (playback.current?.original) void play(Math.round(position * 1_000_000), stream, true);
      else seek(sourceToTimeline(position) / 1_000_000);
    },
    seek,
    solo: (next, sourceSeconds) => {
      if (!asset) return;
      if (playing && next === stream) { stop(); return; }
      setSelection({ id: asset.id, stream: next });
      void play(sourceSeconds === undefined ? cursor : Math.round(sourceSeconds * 1_000_000), next);
    },
    select: (next, sourceSeconds) => {
      if (!asset) return;
      stop();
      if (sourceSeconds !== undefined) setCursor(Math.round(sourceSeconds * 1_000_000));
      setSelection({ id: asset.id, stream: next });
    },
  };
  const editingPaired = !mainMode && paired && (!asset || (asset.id === assets[0]?.id && paired.stream === stream));
  useLayoutEffect(() => liveDemo?.enter({
    path, revision: audioRevision, cursor, duration,
    ready: Boolean(mainMode && review && mainDocument && assets.length === 1 && !speech.loading),
    blocked: busy || playing || preparing || playbackFailed || Boolean(audition || addingMedia || pendingDeletes.length),
    failed: Boolean(syncError || assetReadError || speech.setupError),
    models: speech.models === undefined ? undefined : Boolean(speech.models?.transcribe),
    job: speech.jobs.find(job => job.assetId === "asset-1" && job.stream === 0),
    control: op => speech.control({ assetId: "asset-1", stream: 0 }, op),
    seek: seconds => {
      // Normal seek restarts a playing or failed player. A demo must never do that.
      if (playback.current || playbackFailed || playing || preparing || audition) return false;
      seek(seconds);
      return true;
    },
  }));
  if (mainMode && (!review || !mainDocument)) {
    return <>{exit.dialog}<ProjectOpening title={projectTitle ?? fileName(path)}
      stage={!review ? mainDocument ? "正在读取项目素材" : "正在读取素材和剪辑稿" : "正在读取剪辑稿和时间线"}
      error={(!review && assetReadError) || (!mainDocument && syncError) || undefined}
      onHome={() => exit.requestHome(stop)} /></>;
  }

  return <>{exit.dialog}<ProjectCliActivity path={path} read={liveDemo?.read}><App key={`${path}:${mainMode ? "main" : `${assetId ?? ""}:${stream ?? ""}`}`}
    layoutStorage={localEditorLayout}
    waveformLoading={waveformLoading}
    projectTitle={projectTitle}
    debugTools={showDebugMenu ? <AgentDebugMenu path={path} /> : undefined}
    versionControl={mainMode && mainDocument && <ProjectSnapshots path={path} revision={mainDocument.revision}
      onRestore={async ({ revision, change }) => {
        stop();
        setRange(undefined);
        await refreshMainDocument(revision, change);
      }} />}
    onCopyCodex={mainMode && import.meta.env.VITE_HATECUT_MANUAL_PREVIEW !== "1" ? () => copyEditorHandoff(path) : undefined}
    demo={mainMode ? mainWorkspace : editingPaired ? paired.media.workspace : projection.workspace}
    media={editingPaired ? paired.media : undefined}
    savedEdit={editingPaired ? paired.edit() : undefined} onSave={editingPaired ? paired.save : undefined}
    projectError={audio.failure || assetReadError || (editingPaired ? paired.error || error : undefined)} saveStatus={editingPaired ? paired.saveStatus : undefined} onHome={exit.requestHome}
    cueAlignment={cueAlignment}
    onRetryAlignment={speech.retryCues}
    sequenceTimeline={mainMode && timeline ? {
      sampleRate: timeline.sampleRate,
      sampleCount: timeline.sampleCount,
      rows: sequenceRows,
      words: mainDocument?.words ?? [],
      get boundaries() { return insertionBoundaries(); },
      disabled: busy,
      insert: (id, frame, stream) => {
        if (busy) return;
        setStatus("");
        void act(async () => {
          await commitMain({ op: "insert_asset", assetId: id, stream, atFrame: Math.max(0, Math.min(timeline.sampleCount, frame)) });
          const count = stream === undefined ? assets.find((asset) => asset.id === id)?.media.tracks.length : 1;
          if (count) setStatus(`已插入 ${count} 条音轨`);
          if (!playback.current) setCursor(Math.round(frame * 1_000_000 / timeline.sampleRate));
        });
      },
    } : undefined}
    onVisibleText={(id) => {
      if (playing || preparing) return;
      const placement = mainMode ? mainWords.get(id) : projection.workspace.clipMap.get(id);
      if (placement) focusSpeechAt(Math.round(("startFrame" in placement && typeof placement.startFrame === "number"
        ? placement.startFrame / (timeline?.sampleRate ?? 48000)
        : "start" in placement ? placement.start : 0) * 1_000_000));
    }}
    sourceMarks={mainMode ? mainDocument?.marks ?? [] : editingPaired ? undefined : projection.marks}
    onSourceMark={mainMode && mainDocument ? async (mark) => {
      const started = testTiming && measureTiming.current ? performance.now() : undefined;
      if (started !== undefined) tracePaint("desktop_mark_feedback_paint", started, mainDocument.revision);
      const targets = mark.anchor.ids.flatMap((id) => {
        const target = mainTextTarget(mainWords.get(id));
        return target ? [target] : [];
      });
      await commitMain({ op: "add_mark", kind: mark.type, origin: mark.origin, note: mark.note, targets });
      if (started !== undefined) tracePaint("desktop_mark_saved_paint", started, mainDocument.revision);
    } : !editingPaired && document && assetId && stream !== undefined && projectRevision !== undefined ? async (mark) => {
      const started = testTiming && measureTiming.current ? performance.now() : undefined;
      if (started !== undefined) tracePaint("desktop_mark_feedback_paint", started, projectRevision);
      const selected = new Set(mark.anchor.ids);
      const ids = document.words.flatMap((word, index) => selected.has(`track-word-${index}`) ? [word.id] : []);
      const value = await addEditorTrackMark({
        path, assetId, stream, revision: projectRevision, mark: { ...mark, anchor: { scope: "source", ids } },
      });
      acceptTrackWrite(assetId, stream, value);
      if (started !== undefined) tracePaint("desktop_mark_saved_paint", started, projectRevision);
    } : undefined}
    onCorrectText={mainMode && mainDocument ? async (ids, expected, text) => {
      const first = mainWords.get(ids[0]);
      const last = mainWords.get(ids[ids.length - 1]);
      const target = mainTextTarget(first);
      const through = mainTextTarget(last);
      if (!target || !through || first?.partial || last?.partial || target.clipId !== through.clipId) {
        throw new Error("请在同一音频片段内选择未被剪口截断的文字。");
      }
      await commitMain({ op: "correct_text", target, through, expected, text });
    } : undefined}
    onSourceStructure={mainMode && mainDocument ? async (id, structure) => {
      const target = mainTextTarget(mainWords.get(id));
      if (!target) throw new Error("请重新选择主序列里的文字。");
      await commitMain({ op: "set_structure", target, structure });
    } : !editingPaired && document && assetId && stream !== undefined && projectRevision !== undefined ? async (id, entry) => {
      const wordId = document.words[Number(id.replace(/^track-word-/, ""))]?.id;
      if (!wordId) throw new Error("请在当前文稿中重新选择起点。");
      const value = await writeEditorTrackStructure({
        path, assetId, stream, revision: projectRevision, entry: { ...entry, wordId },
      });
      acceptTrackWrite(assetId, stream, value);
    } : undefined}
    waveActions={mainMode ? mainActions : editingPaired ? undefined : waveActions}
    review={review && review.intents.length > 0 && <LiveReview path={path} snapshot={review}
      busy={busy} error="" describe={(id) => id} onReveal={() => {}}
      onApprove={(id) => void act(async () => { await writeLiveProject(path, { op: "approve", id }); })} />}
    sourceTrack={editingPaired ? undefined : sourceTrack} trackControl={editingPaired ? sourceTrack : undefined}
    startAtSource={cursor / 1_000_000} sourceLibrary={{ assets, selected: assetId, busy, timingPath: path, playbackCache,
    speechModels: speech.models, speechJobs: speech.jobs, speechIssues, speechRepair: speech.repairReview, speechLoading: speech.loading, speechSetupError: speech.setupError, speechControl: (assetId, stream, op) => {
      return speech.control({ assetId, stream }, op).then(job => {
        if (!job) return;
        const waiting = speechTrackState(job).waitingForResume > 0;
        setQueueNotice(waiting && op === "retry_failed" ? "已加入重试队列，继续处理后开始。"
          : waiting && (op === "annotate" || op === "punctuate") ? "已加入后台队列，继续处理后开始。" : "");
      }).catch((failure) => setError(projectError(failure)));
    },
    importSubtitle,
    audition: audition?.issue ? undefined : audition, preview: mainMode ? (asset, stream) => void previewSource(asset, stream) : undefined,
    choose: (id) => {
      const next = assets.find((item) => item.id === id);
      if (!next || next.id === assetId) return;
      stop();
      setCursor(0);
      setSelection({ id, stream: next.media.primaryStreamIndex });
    },
    add: addMedia,
    setPrimary: !paired && !wave?.mutes.some((item) => item.keepStreams.length) && asset && stream !== undefined && asset.media.primaryStreamIndex !== stream ? () => void act(async () => {
      const updated = await setEditorPrimaryTrack(path, asset.id, stream, wave?.revision ?? review?.revision);
      setAssets((previous) => previous.map((item) => item.id === updated.id ? updated : item));
    }) : undefined,
  }} /></ProjectCliActivity>
  {addingMedia && <ImportPage append onBack={closeImport} onSubmit={submitMedia} onImportProject={importProject} />}
  </>;
}

function waveBounds(range: WaveRange) {
  return { startUs: Math.round(range.start * 1_000_000), endUs: Math.round(range.end * 1_000_000) };
}
