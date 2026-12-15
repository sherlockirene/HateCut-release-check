import { useEffect, useMemo, useRef, useState } from "react";
import { readEditorWaveforms, type WaveformTarget } from "../../../platform/nativeEditorMedia";
import type { MainSequenceDocument } from "../../../shared/mainSequence";
import type { MediaAsset } from "../../../shared/multitrack";

type WaveformCache = Record<string, Record<number, number[]>>;

export function useEditorWaveforms(path: string, session: number | undefined, assets: readonly MediaAsset[],
  mainMode: boolean, assetId: string | undefined, timeline: MainSequenceDocument["timeline"] | undefined) {
  const [waveforms, setWaveforms] = useState<WaveformCache>({});
  const waveformCache = useRef<WaveformCache>({});
  const placedAssets = useMemo(() => new Set(timeline?.clips.map((clip) => clip.sourceId)), [timeline]);
  // Identity depends on the requested asset/stream pairs, not unrelated edits or metadata.
  const waveformTargets = JSON.stringify(assets
    .filter((item) => mainMode ? placedAssets.has(item.id) : item.id === assetId)
    .map((item) => [item.id, item.media.tracks.map(({ streamIndex }) => streamIndex)]));
  const [finishedWaveforms, setFinishedWaveforms] = useState<string>();
  useEffect(() => {
    if (!session) return;
    let active = true;
    const tracks = (JSON.parse(waveformTargets) as WaveformTarget[])
      .map(([id, streams]): WaveformTarget => [id, streams.filter(i => !waveformCache.current[id]?.[i])])
      .filter(([, streams]) => streams.length);
    if (!tracks.length) { setFinishedWaveforms(waveformTargets); return; }
    void readEditorWaveforms(path, session, tracks, ([id, index, peaks]) => {
      if (!active) return;
      waveformCache.current[id] = { ...waveformCache.current[id], [index]: peaks };
      setWaveforms(current => ({ ...current, [id]: { ...current[id], [index]: peaks } }));
    }).catch(() => { /* Waveform failure must not prevent editing or playback. */ })
      .finally(() => { if (active) setFinishedWaveforms(waveformTargets); });
    return () => { active = false; };
  }, [path, waveformTargets, session]);

  return { waveforms, waveformLoading: waveformTargets !== "[]" && finishedWaveforms !== waveformTargets };
}
