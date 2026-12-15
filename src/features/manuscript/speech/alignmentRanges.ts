import type { MainSequenceDocument } from "../../../shared/mainSequence";
import type { MediaAsset } from "../../../shared/multitrack";

export type AlignmentActivity = { assetId: string; stream: number; intervals: { startUs: number; endUs: number }[]; includeAligned?: boolean };
export type AlignmentWordRange = { first: string; last: string };

export function alignmentWordRanges(document: MainSequenceDocument | undefined, assets: MediaAsset[], activity: AlignmentActivity[]) {
  const result: AlignmentWordRange[] = [];
  if (!document || !activity.length) return result;
  const { timeline, words } = document;
  const streams = new Map(assets.map((asset) => [asset.id, asset.media.primaryStreamIndex]));
  const frame = (us: number) => Math.round(us * timeline.sampleRate / 1_000_000);
  const windows = new Map<string, { startUs: number; endUs: number; includeAligned?: boolean }[]>();
  for (const { assetId, stream, intervals, includeAligned } of activity) {
    const key = `${assetId}:${stream}`;
    const ranges = windows.get(key) ?? [];
    ranges.push(...intervals.map((interval) => ({ ...interval, includeAligned })));
    windows.set(key, ranges);
  }
  for (const clip of timeline.clips) {
    const stream = clip.stream ?? streams.get(clip.sourceId);
    const sourceStart = clip.sourceStartFrame;
    const sourceEnd = clip.sourceEndFrame;
    if (sourceStart === undefined || sourceEnd === undefined) continue;
    for (const interval of windows.get(`${clip.sourceId}:${stream}`) ?? []) {
      const from = Math.max(sourceStart, frame(interval.startUs));
      const to = Math.min(sourceEnd, frame(interval.endUs));
      if (from >= to) continue;
      const start = clip.timelineStartFrame + from - sourceStart;
      const end = clip.timelineStartFrame + to - sourceStart;
      let low = 0, high = words.length;
      while (low < high) {
        const center = (low + high) >>> 1;
        if (words[center].endFrame <= start) low = center + 1;
        else high = center;
      }
      let current: AlignmentWordRange | undefined;
      for (let index = low; index < words.length && words[index].startFrame < end; index++) {
        const word = words[index];
        if (word.clipId !== clip.id || word.characterTimed && !interval.includeAligned) { current = undefined; continue; }
        if (current) current.last = word.id;
        else {
          current = { first: word.id, last: word.id };
          result.push(current);
        }
      }
    }
  }
  return result;
}
