import { useRef, useState, type RefObject } from "react";
import { nativePlaybackStatus, readPlaybackWave, startNativePlayback, stopNativePlayback, type NativePlaybackActivity } from "../../../platform/nativePlayback";
import type { MainSequenceDocument } from "../../../shared/mainSequence";
import { rebaseMainPosition } from "../../manuscript/document/manuscriptChanges";
import { auditionStartPosition, rebaseAuditionPosition, type MediaAsset, type WaveEdit } from "../../../shared/multitrack";
import { projectError } from "../../projects/projectError";

let nextPlaybackRequest = Date.now() * 100;
type ActivePlayback = { id: number; original: boolean; wave?: WaveEdit; timer?: number;
  main?: MainSequenceDocument; positionUs: number };

export function mapAuditionPosition(positionUs: number, previous?: WaveEdit, current?: WaveEdit) {
  const rate = current?.sampleRate ?? previous?.sampleRate ?? 48_000;
  return Math.round(rebaseAuditionPosition(Math.round(positionUs * rate / 1_000_000),
    previous?.kept, current?.kept) * 1_000_000 / rate);
}

function cancelNativePlayback(active: ActivePlayback) {
  window.clearTimeout(active.timer);
  return stopNativePlayback(active.id);
}

type PlaybackContext = {
  path: string;
  stream?: number;
  asset?: MediaAsset;
  duration: number;
  sourceDuration: number;
  projectRevision?: number;
  audioRevision?: number;
  mainMode: boolean;
  paired: boolean;
  wave?: WaveEdit;
  refreshMainDocument(): Promise<void>;
  onWaveRefresh(id: string, wave: WaveEdit): void;
  focusSpeechAt(position: number): void;
  focusSource(target: { assetId: string; stream: number }, position: number): void;
  protectPlayback(): void;
  testTiming: boolean;
  traceTiming(event: string, durationMs: number, revision?: number): void;
  onCacheActivity(): void;
  clearAudition(): void;
};

export function useNativePlaybackSession(latestMainDocument: RefObject<MainSequenceDocument | undefined>,
  latestWave: RefObject<WaveEdit | undefined>, setError: (message: string) => void) {
  const [cursor, setCursor] = useState(0);
  const [originalPosition, setOriginalPosition] = useState<number>();
  const [playing, setPlaying] = useState(false);
  const [preparing, setPreparing] = useState(false);
  const [auditionAudioRevision, setAuditionAudioRevision] = useState<number>();
  const [cacheOriginal, setCacheOriginal] = useState(false);
  const [caching, setCaching] = useState<NativePlaybackActivity[]>([]);
  const retry = useRef<{ position: number; stream: number; original: boolean } | undefined>(undefined);
  const [playbackFailed, setPlaybackFailed] = useState(false);
  const playback = useRef<ActivePlayback | undefined>(undefined);
  const positionGeneration = useRef(0);

  function stop(keepPosition = false) {
    const generation = ++positionGeneration.current;
    const active = playback.current;
    playback.current = undefined;
    if (active) void cancelNativePlayback(active).then((state) => {
      if (keepPosition && state && generation === positionGeneration.current) {
        const current = latestMainDocument.current;
        setCursor(active.main && current ? rebaseMainPosition(state.positionUs, active.main.timeline, current.timeline)
          : mapAuditionPosition(state.positionUs, active.original ? undefined : active.wave, latestWave.current));
        if (active.original) setOriginalPosition(state.positionUs / 1_000_000);
      }
    }).catch(() => {});
    if (!keepPosition) setOriginalPosition(undefined);
    setPreparing(false);
    setPlaying(false);
    setAuditionAudioRevision(undefined);
    setCaching([]);
    setCacheOriginal(false);
  }

  function dispose() {
    positionGeneration.current++;
    if (playback.current) void cancelNativePlayback(playback.current).catch(() => {});
    playback.current = undefined;
  }

  async function play(context: PlaybackContext, position?: number, requested = context.stream, original = false, switchingMain = false) {
    const { path, stream, asset, duration, sourceDuration, projectRevision, audioRevision, mainMode, paired,
      wave, refreshMainDocument, onWaveRefresh, focusSpeechAt, focusSource, protectPlayback, testTiming,
      traceTiming, onCacheActivity, clearAudition } = context;
    clearAudition();
    if (playback.current && position === undefined && stream === requested) { stop(true); return; }
    const extent = original ? sourceDuration : duration;
    const from = Math.max(0, Math.min(extent, position ?? cursor));
    if (!asset || requested === undefined || projectRevision === undefined || audioRevision === undefined || from >= extent) return;
    const selectedAsset = asset;
    const selectedStream = requested;
    ++positionGeneration.current;
    window.clearTimeout(playback.current?.timer);
    const active: ActivePlayback = { id: ++nextPlaybackRequest, original, wave,
      main: mainMode ? latestMainDocument.current : undefined, positionUs: from };
    playback.current = active;
    setPlaybackFailed(false);
    setCacheOriginal(original);
    setOriginalPosition(original ? from / 1_000_000 : undefined);
    retry.current = { position: from, stream: selectedStream, original };
    setError("");
    setPreparing(true);
    let recordedBuffer = false;
    let underruns = 0;

    function fail(failure: unknown, attempts: number) {
      if (playback.current !== active) return;
      if (attempts < 2 && failure && typeof failure === "object" && "code" in failure && failure.code === "VERSION_CONFLICT") {
        void start(undefined, undefined, undefined, attempts + 1);
        return;
      }
      stop();
      setPlaybackFailed(true);
      setError(projectError(failure));
    }

    async function poll(id: number, attempts: number) {
      try {
        const state = await nativePlaybackStatus(id);
        if (playback.current !== active) return;
        if (!state) { stop(); return; }
        if (state.phase === "failed") { fail(state.error, attempts); return; }
        if ((state.underruns ?? 0) > underruns) {
          underruns = state.underruns ?? 0;
          protectPlayback();
        }
        if (testTiming && !recordedBuffer && state.firstBufferUs != null) {
          recordedBuffer = true;
          traceTiming("desktop_audio_first_buffer", state.firstBufferUs / 1000, state.revision);
        }
        active.positionUs = state.positionUs;
        if (state.phase === "playing" && active.main) {
          setAuditionAudioRevision(active.main.audioRevision ?? active.main.revision);
        }
        if (!original && !(switchingMain && state.phase === "preparing")) {
          const position = mapAuditionPosition(state.positionUs, active.wave, latestWave.current);
          setCursor(position);
          focusSpeechAt(position);
        } else if (original) {
          setOriginalPosition(state.positionUs / 1_000_000);
          setCursor(mapAuditionPosition(state.positionUs, undefined, latestWave.current));
          focusSource({ assetId: selectedAsset.id, stream: selectedStream }, state.positionUs);
        }
        setPreparing(state.phase === "preparing");
        setPlaying(state.phase === "playing");
        if (state.phase === "finished" || state.phase === "stopped") stop();
        else active.timer = window.setTimeout(() => void poll(id, attempts), state.phase === "playing" ? 50 : 100);
      } catch (failure) { fail(failure, attempts); }
    }

    async function start(revision?: number, mediaRevision?: number, geometry?: WaveEdit, attempts = 0) {
      try {
        let requestedPosition = from;
        if (revision === undefined) {
          if (mainMode) {
            const previous = active.main;
            await refreshMainDocument();
            const refreshed = latestMainDocument.current;
            if (!refreshed || playback.current !== active) return;
            if (previous) requestedPosition = rebaseMainPosition(from, previous.timeline, refreshed.timeline);
            active.main = refreshed;
            revision = refreshed.revision;
            mediaRevision = refreshed.audioRevision;
            const end = refreshed.timeline.sampleCount / refreshed.timeline.sampleRate * 1_000_000;
            if (requestedPosition >= end) { stop(); setCursor(end); return; }
          } else {
            const refreshed = await readPlaybackWave(path, selectedAsset.id);
            if (playback.current !== active) return;
            revision = refreshed.revision;
            mediaRevision = refreshed.audioRevision;
            if (!paired) {
              geometry = refreshed;
              onWaveRefresh(selectedAsset.id, refreshed);
            }
          }
        }
        const startUs = original || !geometry ? requestedPosition : auditionStartPosition(requestedPosition, wave, geometry);
        if (startUs === undefined) { stop(); return; }
        if (!original && !switchingMain) setCursor(mapAuditionPosition(startUs, geometry, latestWave.current));
        active.wave = geometry;
        active.positionUs = startUs;
        retry.current = { position: startUs, stream: selectedStream, original };
        if (attempts) active.id = ++nextPlaybackRequest;
        const id = active.id;
        if (!active.main) setAuditionAudioRevision(mediaRevision ?? revision);
        await startNativePlayback({
          path, assetId: mainMode ? null : selectedAsset.id, id,
          request: {
            revision, audioRevision: mediaRevision ?? revision, startUs, original: !mainMode && (original || !geometry),
            stream: !mainMode && (original || !geometry || selectedStream !== selectedAsset.media.primaryStreamIndex) ? selectedStream : null,
          },
        }, (activity) => {
          if (playback.current !== active || active.id !== id) return;
          setCaching(activity);
          onCacheActivity();
        });
        if (playback.current === active) void poll(id, attempts);
      } catch (failure) { fail(failure, attempts); }
    }

    await start(projectRevision, audioRevision, wave);
  }

  return {
    cursor, setCursor, originalPosition, playing, preparing, auditionAudioRevision, cacheOriginal, caching,
    retry, playbackFailed, setPlaybackFailed, playback, stop, dispose, play,
  };
}
