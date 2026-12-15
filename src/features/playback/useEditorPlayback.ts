import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useAudio } from "./audio";
import type { ImportedMedia } from "../projects/import/importMedia";
import type { ManuscriptClip } from "../../shared/workspace";
import { arrangeWaveform, trackName, type SourceTrack } from "../../shared/multitrack";
import { transcriptPlaybackAt, type TranscriptCue } from "../../shared/mainSequence";
import { duration, editSpans, renderChannel, reviewOffset, sliceSpans, waveFile, type Edit, type Span } from "../timeline/timeline";
import type { TextSelection } from "../manuscript/selection/useTextSelection";

function sequencePosition(spans: { start: number; end: number }[], sourceAt: number, fallback: number) {
  let elapsed = 0;
  for (const span of spans) {
    if (sourceAt >= span.start && sourceAt < span.end) return elapsed + sourceAt - span.start;
    elapsed += span.end - span.start;
  }
  return fallback;
}

function peaks(samples: Float32Array) {
  const size = 120;
  const stride = Math.max(1, Math.floor(samples.length / size));
  return Array.from({ length: size }, (_, i) => {
    let peak = 0;
    for (let j = i * stride; j < Math.min((i + 1) * stride, samples.length); j++) {
      peak = Math.max(peak, Math.abs(samples[j]));
    }
    return Math.max(2, Math.sqrt(peak) * 100);
  });
}

export function useEditorPlayback({ media, isActive, sourceTrack, trackControl, source, startAtSource, speechCues,
  initialEdit, edit, order, clipOf, view, revision, selection, setNotice }: {
  media?: ImportedMedia;
  isActive: boolean;
  sourceTrack?: SourceTrack;
  speechCues?: ManuscriptClip[];
  trackControl?: SourceTrack;
  source: Span;
  startAtSource?: number;
  initialEdit: Edit;
  edit: Edit;
  order: string[];
  clipOf(id: string): ManuscriptClip;
  view: "source" | "edit";
  revision?: number;
  selection: Pick<TextSelection, "first" | "active" | "chosen" | "kept" | "dismissSelection">;
  setNotice(message: string): void;
}) {
  const { first, active, chosen, kept, dismissSelection } = selection;
  const [position, setPosition] = useState(() => {
    if (!startAtSource || !trackControl) return 0;
    return sequencePosition(editSpans(initialEdit.order.map((id) => ({ ...clipOf(id), id })), initialEdit), startAtSource, 0);
  });
  const [timelineSeek, setTimelineSeek] = useState(0);
  const [followPlayback, setFollowPlayback] = useState(true);
  const pauseFollowing = useCallback(() => setFollowPlayback(false), []);
  const audio = useAudio(media?.buffer, isActive && !sourceTrack);
  const lastRevision = useRef(revision);
  useEffect(() => {
    if (lastRevision.current !== revision) audio.stop();
    lastRevision.current = revision;
  }, [revision, audio.stop]);
  const clipsInSequence = useMemo(() => speechCues && sourceTrack?.sequenceOnly ? speechCues : edit.order.map((id) => ({ ...clipOf(id), id })), [edit.order, clipOf, speechCues, sourceTrack?.sequenceOnly]);
  const editedSpans = useMemo(() => speechCues && sourceTrack?.sequenceOnly ? [] : editSpans(clipsInSequence, edit), [clipsInSequence, edit, speechCues, sourceTrack?.sequenceOnly]);
  const spans = useMemo(() => view === "edit" ? editedSpans : [source], [editedSpans, view, source]);
  const total = sourceTrack?.duration ?? duration(spans);
  const levels = useMemo(() => audio.buffer ? peaks(renderChannel(audio.buffer, spans)).map((level) => level / 100) : [], [audio.buffer, spans]);
  const currentPosition = sourceTrack?.position ?? (trackControl?.playing
    ? sequencePosition(spans, trackControl.position, position)
    : audio.playing === "sequence" ? audio.position : position);
  const ready = sourceTrack ? total > 0 : Boolean(audio.buffer);
  const playing = Boolean(sourceTrack?.playing || trackControl?.playing || audio.playing);
  const tracks = sourceTrack ?? trackControl;
  const sourceWaveforms = trackControl?.waveforms;
  const sourceDuration = trackControl?.duration ?? 0;
  const arrangedWaveforms = useMemo(() => view === "edit" && sourceWaveforms
    ? Object.fromEntries(Object.entries(sourceWaveforms).map(([id, peaks]) => [
        id, arrangeWaveform(peaks, sourceDuration, spans),
      ]))
    : sourceWaveforms, [sourceWaveforms, sourceDuration, spans, view]);

  const originalPosition = sourceTrack?.originalPosition ?? trackControl?.originalPosition;
  const sourceAudition = originalPosition !== undefined || (!sourceTrack && audio.playing === "original");
  const nativeCuePositions = sourceTrack?.cuePositionsUs;
  const nativeSequence = Boolean(sourceTrack?.sequenceOnly);
  const playbackCues = useMemo(() => {
    if (nativeSequence && speechCues) return speechCues;
    const cues: TranscriptCue[] = [];
    const removed = new Set(edit.deleted);
    let editedAt = 0;
    for (const id of order) {
      const clip = clipOf(id);
      const mapped = sourceAudition ? undefined : nativeCuePositions?.get(id);
      if (mapped?.removed || (!nativeSequence && !nativeCuePositions && view === "edit" && !sourceAudition && removed.has(id))) continue;
      const length = clip.end - clip.start;
      const start = mapped ? mapped.start / 1_000_000
        : nativeSequence ? clip.start
        : view === "source" || sourceAudition ? clip.start - source.start : editedAt;
      const end = mapped ? mapped.end / 1_000_000 : start + length;
      editedAt += length;
      if (!clip.untranscribed && end > start) cues.push({ id, start, end, characterTimed: clip.characterTimed });
    }
    return cues.sort((a, b) => a.end - b.end);
  }, [order, clipOf, edit.deleted, view, source.start, nativeCuePositions, nativeSequence, sourceAudition, speechCues]);

  const playbackPosition = originalPosition ?? (!sourceTrack && audio.playing ? audio.position : currentPosition);
  const playbackCue = nativeSequence && sourceTrack?.auditionVersion
    ? undefined : transcriptPlaybackAt(playbackCues, playbackPosition, playing);

  function seekSelection(id: string, keepPlayback: boolean) {
    if (keepPlayback) { pauseFollowing(); return; }
    audio.stop();
    if (sourceTrack) {
      if (sourceTrack.sequenceOnly || !sourceTrack.seekSource) sourceTrack.seek(clipOf(id).start);
      else sourceTrack.seekSource(clipOf(id).start);
    }
    if (trackControl?.playing) trackControl.seek(clipOf(id).start);
    setPosition(view === "edit" ? reviewOffset(clipsInSequence, edit, id) : clipOf(id).start - source.start);
  }

  function preview(kind: "original" | "edited") {
    if (sourceTrack) {
      if (active) (kind === "original" ? sourceTrack.playSource ?? sourceTrack.play : sourceTrack.play)(active.start);
      return;
    }
    if (audio.playing === kind) {
      audio.stop();
      return;
    }
    if (!active || !first) return;
    const originalStart = Math.min(...chosen.map((id) => clipOf(id).start));
    const originalEnd = Math.max(...chosen.map((id) => clipOf(id).end));
    const left = kind === "original" ? originalStart - source.start : reviewOffset(clipsInSequence, edit, first);
    const right = kind === "original" ? originalEnd - source.start : left + kept.reduce((sum, id) => {
      const { start, end } = clipOf(id);
      return sum + end - start;
    }, 0);
    const begin = Math.max(0, left - 1.25);
    void audio.play(kind, sliceSpans(kind === "original" ? [source] : editedSpans, begin, right + 1.75), begin);
  }

  function playSequence() {
    if (sourceTrack) { sourceTrack.play(); return; }
    if (trackControl?.playing) { trackControl.play(); return; }
    if (audio.playing) {
      if (audio.playing === "sequence") setPosition(Math.min(audio.position, total));
      audio.stop();
    } else {
      const start = position >= total - 0.03 ? 0 : position;
      void audio.play("sequence", sliceSpans(spans, start, total), start);
    }
  }

  function download() {
    if (!audio.buffer || !editedSpans.length) return;
    const buffer = audio.buffer;
    const channels = Array.from({ length: buffer.numberOfChannels }, (_, channel) => renderChannel(buffer, editedSpans, channel));
    const url = URL.createObjectURL(new Blob([waveFile(channels, buffer.sampleRate)], { type: "audio/wav" }));
    const link = document.createElement("a");
    link.href = url;
    link.download = `${media ? media.name.replace(/\.[^.]+$/, "") : "剪辑"}-剪后.wav`;
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 3000);
    setNotice("已生成剪后 WAV");
  }

  const activeTrack = tracks?.tracks.find((track) => track.streamIndex === tracks.track);
  const trackStatus = sourceTrack?.sequenceOnly ? "剪后稿" : activeTrack ? trackName(activeTrack) : view === "edit" ? "剪后稿" : "源稿";
  const sourcePosition = () => trackControl ? sliceSpans(spans, currentPosition, total)[0]?.start : undefined;

  function resumeFollowing() {
    setFollowPlayback(true);
    setTimelineSeek(value => value + 1);
  }

  function seek(next: number) {
    dismissSelection();
    resumeFollowing();
    if (sourceTrack) sourceTrack.seek(next);
    else { audio.stop(); setPosition(next); }
  }

  function selectTrack(stream: number) {
    if (tracks && stream !== tracks.track) tracks.select(stream, sourcePosition());
  }

  function soloTrack(stream: number) {
    if (!tracks) return;
    audio.stop();
    if (tracks.solo) tracks.solo(stream, sourcePosition());
    else if (stream === tracks.track) tracks.play();
    else tracks.select(stream, sourcePosition());
  }

  function positionForView(next: "source" | "edit") {
    audio.stop();
    setPosition(next === "edit" && first ? reviewOffset(clipsInSequence, edit, first) : active ? active.start - source.start : 0);
  }

  function positionAfterEdit(next: Edit, id: string) {
    setPosition(reviewOffset(next.order.map(key => ({ ...clipOf(key), id: key })), next, id));
  }

  return {
    currentPosition, total, ready, playing, trackStatus, levels, playbackCue, followPlayback, timelineSeek,
    tracks: trackControl ? { ...trackControl, waveforms: arrangedWaveforms } : tracks,
    auditioning: Boolean(sourceTrack?.playing || trackControl?.playing), previewKind: audio.playing,
    error: audio.error, stop: audio.stop, hasEditedAudio: editedSpans.length > 0 || Boolean(nativeSequence && speechCues?.length),
    playSequence, preview, download, seek, seekSelection, selectTrack, soloTrack, resumeFollowing,
    pauseFollowing, positionAfterEdit, positionForView,
  };
}

export type EditorPlayback = ReturnType<typeof useEditorPlayback>;
