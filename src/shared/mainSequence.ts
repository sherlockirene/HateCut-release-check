import type { MainSequenceTrace, ManuscriptGroup, SourceEmotion, Workspace } from "./workspace";
import { fileName, trackName, type MediaAsset } from "./multitrack";
import { speechWorkspace } from "./speechPages";
import type { Mark } from "../features/manuscript/annotations/marks";

export type MainSequenceClip = {
  id: string;
  sourceId: string;
  occurrence?: string;
  timelineStartFrame: number;
  timelineEndFrame: number;
  sourceStartFrame?: number;
  sourceEndFrame?: number;
  stream?: number;
};

export type MainSequenceWord = {
  id: string;
  clipId: string;
  occurrence?: string;
  wordId?: string;
  text: string;
  startFrame: number;
  endFrame: number;
  sourceStartFrame?: number;
  sourceEndFrame?: number;
  partial: boolean;
  characterTimed?: boolean;
  emotion?: SourceEmotion;
  cutBefore?: { frame: number; skippedFrames: number | null } | null;
  paragraphStart?: boolean;
  paragraphJoin?: boolean;
  heading?: { level: 1 | 2 | 3; title: string; summary?: string | null } | null;
};

export function mainTextTarget(word: MainSequenceWord | undefined) {
  return word?.wordId ? { clipId: word.clipId, wordId: word.wordId,
    expectedStartFrame: word.sourceStartFrame, expectedEndFrame: word.sourceEndFrame } : undefined;
}

export type MainSequenceDocument = {
  sequenceId: "main";
  revision: number;
  audioRevision?: number;
  change?: number;
  canUndo: boolean;
  canRedo: boolean;
  desktopCanUndo?: boolean;
  desktopCanRedo?: boolean;
  words: MainSequenceWord[];
  marks?: Mark[];
  editTraces?: MainSequenceTrace[];
  timeline: { sampleRate: number; sampleCount: number; clips: MainSequenceClip[] };
};

export type ManuscriptChange = Omit<MainSequenceDocument, "sequenceId" | "change"> & {
  baseChange: number;
  change: number;
  remove: string[];
  speech?: { assetId: string; stream: number; clipId: string | null; fromFrame: number; toFrame: number };
};
export type ManuscriptFeed = { reset: boolean; changes: ManuscriptChange[] };

export function projectMainSequence(document: MainSequenceDocument | undefined, assets: MediaAsset[]): Workspace {
  const speech = document && speechWorkspace(document, assets);
  if (speech) return speech;
  const editTraces = { before: new Map<string, MainSequenceTrace[]>(), trailing: [] as MainSequenceTrace[] };
  const groups: ManuscriptGroup[] = [];
  const paragraphs = new Map<string, string>();
  const clipMap = new Map<string, import("./workspace").ManuscriptClip>();
  const names = new Map(assets.map((asset) => [asset.id, fileName(asset.path)]));
  if (document) {
    const { words, timeline } = document;
    let nextWord = 0;
    const traces = (document.editTraces ?? []).flatMap((trace): MainSequenceTrace[] => {
      if (trace.kind === "insert") return [];
      if (trace.kind !== "move" || !trace.moveId || trace.fromFrame === undefined) return [trace];
      return [trace, { ...trace, kind: "move_origin", frame: trace.fromFrame, peerFrame: trace.frame }];
    });
    for (const trace of traces.sort((a, b) => a.frame - b.frame)) {
      while (nextWord < words.length && words[nextWord].endFrame <= trace.frame) nextWord++;
      const anchor = words[nextWord]?.id;
      if (anchor) {
        const list = editTraces.before.get(anchor) ?? [];
        list.push(trace);
        editTraces.before.set(anchor, list);
      } else {
        editTraces.trailing.push(trace);
      }
    }
    const clips = new Map(timeline.clips.map((clip) => [clip.id, clip]));
    let lastSource: string | undefined;
    let paragraph = "";
    let length = 0;
    let sourceWindow: number | undefined;
    for (const word of words) {
      const start = word.startFrame / timeline.sampleRate;
      const clip = clips.get(word.clipId);
      const newSource = clip?.sourceId !== lastSource;
      if (!groups.length || (newSource && !word.paragraphJoin) || word.heading) {
        const title = word.heading?.title ?? (clip && names.get(clip.sourceId)) ?? word.clipId;
        const level = word.heading?.level;
        groups.push({ id: groups.length, start, label: title, level, summary: word.heading?.summary });
        paragraph = word.id;
        length = 0;
      }
      const currentWindow = word.sourceStartFrame === undefined ? undefined : Math.floor(word.sourceStartFrame / (timeline.sampleRate * 20));
      const automaticBreak = currentWindow === undefined ? length >= 150 : currentWindow !== sourceWindow;
      if (!word.paragraphJoin && (word.paragraphStart || automaticBreak)) { paragraph = word.id; length = 0; }
      sourceWindow = currentWindow;
      const cut = word.cutBefore ? { position: word.cutBefore.frame / timeline.sampleRate,
        label: word.cutBefore.skippedFrames ? `跳过 ${Math.round(word.cutBefore.skippedFrames * 1000 / timeline.sampleRate)} 毫秒源音频` : "片段接点" } : undefined;
      clipMap.set(word.id, { id: word.id, start, end: word.endFrame / timeline.sampleRate, text: word.text,
        group: groups.length - 1, cut, emotion: word.emotion && { ...word.emotion, occurrence: word.occurrence ?? word.clipId }, characterTimed: word.characterTimed && !word.partial, risk: word.partial ? "这条字幕只保留了部分音频。正文沿用原字幕，删字位置需要字级对齐。" : undefined });
      paragraphs.set(word.id, paragraph);
      length += word.text.length;
      lastSource = clip?.sourceId;
    }
  }
  const order = [...clipMap.keys()];
  return { source: { start: 0, end: document ? document.timeline.sampleCount / document.timeline.sampleRate : 0 },
    groups, order, firstEdit: { order, deleted: [] }, clipMap, paragraphs, editTraces };
}

export const assetDragType = "application/x-podcast-asset";
export type AssetDrag = { asset: MediaAsset; stream?: number };
export function assetDragToken({ asset, stream }: AssetDrag) {
  return `podcast-asset:${asset.id}:${stream ?? "all"}`;
}

export function timelineInsertion(
  x: number, width: number, total: number, boundaries: readonly number[],
  words: readonly { startFrame: number; endFrame: number }[], exact = false,
) {
  const frame = Math.round(total * Math.max(0, Math.min(1, x / Math.max(1, width))));
  const index = lowerBound(boundaries.length, (i) => boundaries[i] >= frame);
  const before = boundaries[index - 1] ?? 0;
  const after = boundaries[index] ?? total;
  const nearest = frame - before <= after - frame ? before : after;
  const snapped = !exact && Math.abs(nearest - frame) * width <= total * 8;
  const target = snapped ? nearest : frame;
  const word = words[lowerBound(words.length, (i) => words[i].endFrame > target)];
  return { frame: target, snapped, risk: Boolean(word && word.startFrame < target && target < word.endFrame) };
}

function lowerBound(length: number, includes: (index: number) => boolean) {
  let left = 0;
  let right = length;
  while (left < right) {
    const mid = Math.floor((left + right) / 2);
    if (includes(mid)) right = mid;
    else left = mid + 1;
  }
  return left;
}

export type TranscriptCue = { id: string; start: number; end: number; characterTimed?: boolean };
export type TranscriptPlaybackKind = "character" | "cue" | "gap" | "located";

export function transcriptPlaybackAt(cues: readonly TranscriptCue[], time: number, playing: boolean) {
  const index = lowerBound(cues.length, (i) => cues[i].end > time);
  const next = cues[index];
  const inside = next && next.start <= time;
  const cue = !playing ? next ?? cues[index - 1] : inside ? next : cues[index - 1];
  if (!cue) return undefined;
  const kind: TranscriptPlaybackKind = !cue.characterTimed ? "cue" : !playing ? "located" : inside ? "character" : "gap";
  return { id: cue.id, kind };
}

type LaneClip = { id: string; label: string; startFrame: number; endFrame: number };
export type MainTimelineRow = { id: string; label: string; asset?: string; clips: LaneClip[]; peaks: number[] };

export function mainTimelineRows(
  timeline: MainSequenceDocument["timeline"],
  assets: MediaAsset[],
  peaks: Record<string, Record<number, number[]>>,
): MainTimelineRow[] {
  const { sampleRate, sampleCount, clips } = timeline;
  const output: MainTimelineRow = { id: "output", label: "成片", clips: [], peaks: [] };
  const rows = new Map<string, MainTimelineRow>();
  const media = new Map(assets.map((asset) => [asset.id, asset]));
  const frame = (us: number) => Math.round(us * sampleRate / 1_000_000);

  function add(row: MainTimelineRow, asset: MediaAsset, stream: number, clip: MainSequenceClip, start: number, end: number) {
    if (start >= end) return;
    const name = fileName(asset.path);
    const sourceStart = clip.sourceStartFrame ?? 0;
    const startFrame = clip.timelineStartFrame + start - sourceStart;
    const endFrame = clip.timelineStartFrame + end - sourceStart;
    row.clips.push({ id: clip.id, label: name, startFrame, endFrame });
    const levels = peaks[asset.id]?.[stream];
    const sourceCount = frame(asset.media.durationUs ?? 0);
    if (!levels?.length || !sourceCount || !sampleCount) return;
    if (!row.peaks.length) row.peaks = Array(960).fill(0);
    const size = row.peaks.length;
    for (let i = Math.floor(startFrame * size / sampleCount); i < Math.ceil(endFrame * size / sampleCount); i++) {
      const from = Math.max(start, sourceStart + i * sampleCount / size - clip.timelineStartFrame);
      const to = Math.min(end, sourceStart + (i + 1) * sampleCount / size - clip.timelineStartFrame);
      const first = Math.floor(from * levels.length / sourceCount);
      const last = Math.min(levels.length, Math.ceil(to * levels.length / sourceCount));
      for (let sample = first; sample < last; sample++) {
        row.peaks[i] = Math.max(row.peaks[i], levels[sample]);
      }
    }
  }

  for (const clip of clips) {
    const asset = media.get(clip.sourceId);
    if (!asset) continue;
    const start = clip.sourceStartFrame ?? 0;
    const end = clip.sourceEndFrame ?? start + clip.timelineEndFrame - clip.timelineStartFrame;
    add(output, asset, clip.stream ?? asset.media.primaryStreamIndex, clip, start, end);
    const origin = asset.media.startUs ?? 0;
    for (const track of asset.media.tracks) {
      if (clip.stream !== undefined && clip.stream !== track.streamIndex) continue;
      const key = `${asset.id}:${track.streamIndex}`;
      let row = rows.get(key);
      if (!row) {
        row = { id: key, label: trackName(track), asset: fileName(asset.path), clips: [], peaks: [] };
        rows.set(key, row);
      }
      const offset = (track.startUs ?? origin) - origin;
      add(row, asset, track.streamIndex, clip, Math.max(start, frame(offset)),
        track.durationUs == null ? end : Math.min(end, frame(offset + track.durationUs)));
    }
  }
  return [output, ...rows.values()];
}

export function sourceIntervalInSequence(
  timeline: MainSequenceDocument["timeline"], asset: MediaAsset, stream: number, startUs: number, endUs: number,
) {
  const track = asset.media.tracks.find((item) => item.streamIndex === stream);
  if (!track) return undefined;
  const origin = asset.media.startUs ?? 0;
  const trackStart = (track.startUs ?? origin) - origin;
  const frame = (us: number) => Math.round(us * timeline.sampleRate / 1_000_000);
  const from = frame(Math.max(startUs, trackStart));
  const to = frame(Math.min(endUs, track.durationUs == null ? endUs : trackStart + track.durationUs));
  let first: number | undefined;
  for (const clip of timeline.clips) {
    if (clip.sourceId !== asset.id || (clip.stream !== undefined && clip.stream !== stream)) continue;
    const start = clip.sourceStartFrame ?? 0;
    const end = clip.sourceEndFrame ?? start + clip.timelineEndFrame - clip.timelineStartFrame;
    const intersection = Math.max(from, start);
    if (intersection >= Math.min(to, end)) continue;
    const placed = clip.timelineStartFrame + intersection - start;
    first = first === undefined ? placed : Math.min(first, placed);
  }
  return first === undefined ? undefined : first / timeline.sampleRate;
}
