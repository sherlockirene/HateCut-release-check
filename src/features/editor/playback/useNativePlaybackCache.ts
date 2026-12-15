import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { readNativePlaybackCache, type NativePlaybackActivity } from "../../../platform/nativePlayback";
import type { MainSequenceDocument } from "../../../shared/mainSequence";
import { projectCacheRanges, type CacheFrameRange, type WaveEdit } from "../../../shared/multitrack";

type Context = {
  path: string;
  assetId?: string;
  stream?: number;
  primaryStream?: number;
  audioRevision?: number;
  wave?: WaveEdit;
  latestWave: RefObject<WaveEdit | undefined>;
  duration: number;
  mainMode: boolean;
  timeline?: MainSequenceDocument["timeline"];
  cacheOriginal: boolean;
  caching: NativePlaybackActivity[];
};

export function useNativePlaybackCache({ path, assetId, stream, primaryStream, audioRevision,
  wave, latestWave, duration, mainMode, timeline, cacheOriginal, caching }: Context) {
  const [cacheReady, setCacheReady] = useState<CacheFrameRange[]>([]);
  const cacheRefresh = useRef<(() => void) | undefined>(undefined);
  const hasWave = Boolean(wave);
  const cacheStream = cacheOriginal || !wave || stream !== primaryStream ? stream : null;
  useEffect(() => {
    setCacheReady([]);
    if (audioRevision === undefined || (mainMode ? !duration : !assetId || stream === undefined)) return;
    const revision = audioRevision;
    let active = true;
    let pending = false;
    let queued = false;
    async function refreshCache() {
      if (pending) { queued = true; return; }
      pending = true;
      try {
        const view = await readNativePlaybackCache({
          path, assetId: mainMode ? null : assetId, audioRevision: revision,
          stream: mainMode ? null : cacheStream, original: !mainMode && (cacheOriginal || !hasWave),
        });
        if (!active) return;
        const next = projectCacheRanges(view.ready, cacheOriginal ? latestWave.current?.kept : undefined);
        setCacheReady((current) => current.length === next.length &&
          current.every((range, i) => range.start === next[i].start && range.end === next[i].end) ? current : next);
      } catch {
        // A transient read error leaves the last confirmed ranges visible.
      } finally {
        pending = false;
        if (queued && active) {
          queued = false;
          void refreshCache();
        }
      }
    }
    const requestRefresh = () => void refreshCache();
    cacheRefresh.current = requestRefresh;
    requestRefresh();
    // Keep the green line cadence. Slow I/O should not queue a second scan
    // on every tick; only actual playback events get one trailing refresh.
    const timer = window.setInterval(() => { if (!pending) requestRefresh(); }, 700);
    return () => {
      active = false;
      if (cacheRefresh.current === requestRefresh) cacheRefresh.current = undefined;
      window.clearInterval(timer);
    };
  }, [path, assetId, audioRevision, stream, cacheStream, cacheOriginal, hasWave, mainMode, duration]);

  const cacheLine = useMemo(() => {
    const seconds = (range: CacheFrameRange) => ({ start: range.start / 48_000, end: range.end / 48_000 });
    if (mainMode && timeline) {
      const active = timeline.clips.flatMap((clip) => caching.flatMap(({ assetId, source }) => {
        if (assetId !== clip.sourceId) return [];
        const offset = clip.sourceStartFrame ?? 0;
        const start = Math.max(offset, source.start);
        const end = Math.min(clip.sourceEndFrame ?? offset + clip.timelineEndFrame - clip.timelineStartFrame, source.end);
        return start < end ? [seconds({ start: clip.timelineStartFrame + start - offset,
          end: clip.timelineStartFrame + end - offset })] : [];
      }));
      return { ready: cacheReady.map(seconds), active };
    }
    const requested = caching.filter(({ assetId: id }) => id === assetId).map(({ source }) => source)
      .sort((a, b) => a.start - b.start);
    return { ready: cacheReady.map(seconds), active: projectCacheRanges(requested, wave?.kept).map(seconds) };
  }, [assetId, caching, cacheReady, wave?.kept, mainMode, timeline]);

  return { cacheLine, refreshCacheCoverage: () => cacheRefresh.current?.() };
}
