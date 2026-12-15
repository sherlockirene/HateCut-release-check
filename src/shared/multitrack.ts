import type { SourceEmotion } from "./workspace";
import type { ManuscriptClip, ManuscriptGroup, Workspace } from "./workspace";
import type { Mark } from "../features/manuscript/annotations/marks";

export type AudioTrack = {
  streamIndex: number;
  title: string | null;
  startUs: number | null;
  durationUs: number | null;
};

export type MediaAsset = {
  id: string;
  path: string;
  alignmentStatus: "pending" | "partial" | "ready";
  alignedStreams: number[];
  media: { startUs: number | null; durationUs: number | null; primaryStreamIndex: number; tracks: AudioTrack[] };
};

export type TrackDocument = {
  emotions?: SourceEmotion[];
  words: { id: string; text: string; startUs: number; endUs: number; characterTimed?: boolean }[];
  marks: { id: string; type: string; origin?: string; note?: string; anchor: { ids: string[] } }[];
  outline: { id: string; label: string; firstWordId: string; lastWordId: string }[];
  structure?: (StructureKind & { wordId: string })[];
};

export type StructureKind = { kind: "heading"; title: string; level: 1 | 2 | 3 } | { kind: "paragraph" } | { kind: "remove" };

export type OutlineNode = ManuscriptGroup & { level: 1 | 2 | 3; children: OutlineNode[]; placeholder?: boolean };

export function buildOutline(groups: ManuscriptGroup[]) {
  const roots: OutlineNode[] = [];
  const ancestors: OutlineNode[] = [];
  let nextPlaceholder = -1;
  for (const group of groups) {
    if (!group.level) continue;
    while (ancestors.length && ancestors[ancestors.length - 1].level >= group.level) ancestors.pop();
    let parent = ancestors[ancestors.length - 1];
    while ((parent?.level ?? 0) + 1 < group.level) {
      const level = ((parent?.level ?? 0) + 1) as 1 | 2;
      const placeholder: OutlineNode = { id: nextPlaceholder--, start: group.start, level,
        label: level === 1 ? "未归入一级标题" : "未归入二级标题", children: [], placeholder: true };
      (parent?.children ?? roots).push(placeholder);
      ancestors.push(placeholder);
      parent = placeholder;
    }
    const node: OutlineNode = { ...group, level: group.level, children: [] };
    (parent?.children ?? roots).push(node);
    ancestors.push(node);
  }
  return roots;
}

export function trackName(track: AudioTrack) {
  return track.title?.trim() || `音轨 #${track.streamIndex}`;
}

export function fileName(path: string) {
  return path.split(/[\\/]/).pop() || path;
}

export type CacheFrameRange = { start: number; end: number };

export function projectCacheRanges(ranges: CacheFrameRange[], kept?: CacheFrameRange[]) {
  if (!kept) return ranges;
  const projected: CacheFrameRange[] = [];
  let position = 0;
  for (const span of kept) {
    for (const range of ranges) {
      const start = Math.max(span.start, range.start);
      const end = Math.min(span.end, range.end);
      if (start >= end) continue;
      const piece = { start: position + start - span.start, end: position + end - span.start };
      const previous = projected[projected.length - 1];
      if (previous && piece.start <= previous.end) previous.end = Math.max(previous.end, piece.end);
      else projected.push(piece);
    }
    position += span.end - span.start;
  }
  return projected;
}

export function rebaseAuditionPosition(
  frame: number, previous?: CacheFrameRange[], current?: CacheFrameRange[],
) {
  if (previous === current) return frame;
  let source = frame;
  if (previous) {
    let remaining = frame;
    source = 0;
    for (const span of previous) {
      const length = span.end - span.start;
      source = span.start + Math.min(remaining, length);
      if (remaining < length) break;
      remaining -= length;
    }
  }
  if (!current) return source;
  let position = 0;
  let nextSource = Infinity;
  let nextPosition = 0;
  for (const span of current) {
    if (source >= span.start && source < span.end) return position + source - span.start;
    if (span.start > source && span.start < nextSource) {
      nextSource = span.start;
      nextPosition = position;
    }
    position += span.end - span.start;
  }
  return nextSource < Infinity ? nextPosition : position;
}

export function auditionStartPosition(positionUs: number, previous: Pick<WaveEdit, "kept"> | undefined,
  current: Pick<WaveEdit, "kept" | "sampleRate" | "sampleCount">) {
  const frame = rebaseAuditionPosition(Math.round(positionUs * current.sampleRate / 1_000_000),
    previous?.kept, current.kept);
  return frame < current.sampleCount ? Math.round(frame * 1_000_000 / current.sampleRate) : undefined;
}

export type SourceTrack = {
  name: string;
  sequenceOnly?: boolean;
  cuePositionsUs?: ReadonlyMap<string, { start: number; end: number; removed: boolean }>;
  originalPosition?: number;
  track: number;
  tracks: AudioTrack[];
  primary?: number;
  waveforms?: Record<number, number[]>;
  solo?(stream: number, sourceSeconds?: number): void;
  position: number;
  duration: number;
  playing: boolean;
  preparing?: boolean;
  cache?: { ready: WaveRange[]; active: WaveRange[] };
  retryPlayback?(): void;
  auditionVersion?: { playing: number; current: number };
  error: string;
  play(position?: number): void;
  seek(position: number): void;
  seekSource?(position: number): void;
  playSource?(position: number): void;
  select(stream: number, sourceSeconds?: number): void;
};

export function projectTrack(asset?: MediaAsset, document?: TrackDocument, wave?: WaveEdit) {
  const origin = asset?.media.startUs ?? 0;
  const clipMap = new Map<string, ManuscriptClip>();
  const paragraphs = new Map<string, string>();
  const ids = new Map(document?.words.map((word, index) => [word.id, `track-word-${index}`]));
  const headings = new Map(document?.outline.map((item) => [item.firstWordId, { title: item.label, level: 1 as 1 | 2 | 3 }]));
  const structure = new Map(document?.structure?.map((entry) => [entry.wordId, entry]));
  const groups: Workspace["groups"] = [];
  const placements = new Map<string, { start: number; end: number; removed: boolean }>();
  const words = document?.words ?? [];
  let cursor = 0;
  const orderedSpans = wave?.kept.map(({ start, end }) => {
    const span = { start, end, at: cursor };
    cursor += end - start;
    return span;
  }).sort((a, b) => a.start - b.start) ?? [];
  let indexSpan = 0;
  let emotionIndex = 0;
  const emotions = document?.emotions ?? [];
  const orderedWords = words.map((word) => {
    const id = ids.get(word.id)!;
    const sampleRate = wave?.sampleRate ?? 1_000_000;
    const start = Math.round((word.startUs - origin) * sampleRate / 1_000_000);
    const end = Math.round((word.endUs - origin) * sampleRate / 1_000_000);
    while (indexSpan < orderedSpans.length && orderedSpans[indexSpan].end <= start) indexSpan++;
    const span = orderedSpans[indexSpan];
    const hit = span && span.start < end;
    const startFrame = !wave ? start : hit ? span.at + Math.max(0, start - span.start) : span?.at ?? cursor;
    let endFrame = !wave ? end : hit ? span.at + Math.min(span.end, end) - span.start : startFrame;
    let lastSpan = indexSpan;
    while (hit && lastSpan + 1 < orderedSpans.length && orderedSpans[lastSpan + 1].start < end) {
      const current = orderedSpans[lastSpan++];
      const next = orderedSpans[lastSpan];
      if (current.at + current.end - current.start !== next.at) break;
      endFrame = next.at + Math.min(next.end, end) - next.start;
    }
    placements.set(id, { start: Math.round(startFrame * 1_000_000 / sampleRate), end: Math.round(endFrame * 1_000_000 / sampleRate), removed: Boolean(wave && !hit) });
    const midpoint = (word.startUs + word.endUs) / 2;
    while (emotionIndex < emotions.length && emotions[emotionIndex].endUs <= midpoint) emotionIndex++;
    const note = emotions[emotionIndex];
    return { word, startFrame, emotion: note && note.startUs <= midpoint ? note : undefined };
  }).sort((a, b) => a.startFrame - b.startFrame);
  let paragraph = "";
  let paragraphLength = 0;
  let previousEnd = origin;
  let previousEndsSentence = false;
  for (const [index, { word, emotion }] of orderedWords.entries()) {
    const id = ids.get(word.id)!;
    const start = Math.max(0, word.startUs - origin) / 1_000_000;
    const entry = structure.get(word.id);
    const heading = entry?.kind === "heading" ? entry : headings.get(word.id);
    const startsChapter = !groups.length || heading !== undefined;
    if (startsChapter) {
      groups.push({ id: groups.length, label: heading?.title ?? "文稿", start: (placements.get(id)?.start ?? 0) / 1_000_000, level: heading?.level });
    }
    const length = [...word.text].length;
    if (index === 0 || startsChapter || entry?.kind === "paragraph" || word.startUs - previousEnd >= 800_000 ||
        (previousEndsSentence && paragraphLength >= 100) || paragraphLength + length > 180) {
      paragraph = id;
      paragraphLength = 0;
    }
    clipMap.set(id, { id, text: word.text, start, end: (word.endUs - origin) / 1_000_000,
      characterTimed: word.characterTimed, emotion, group: groups.length - 1 });
    paragraphs.set(id, paragraph);
    paragraphLength += length;
    previousEnd = word.endUs;
    previousEndsSentence = /[。！？!?…][”」』）’\s]*$/u.test(word.text);
  }
  const order = [...clipMap.keys()];
  const end = (asset?.media.durationUs ?? Math.max(0, (document?.words[order.length - 1]?.endUs ?? origin) - origin)) / 1_000_000;
  const marks: Mark[] = (document?.marks ?? []).map((mark) => ({
    ...mark, origin: mark.origin === "agent" ? "agent" : "user", anchor: {
      scope: "source", ids: mark.anchor.ids.flatMap((id) => { const mapped = ids.get(id); return mapped ? [mapped] : []; }),
    },
  }));
  const workspace: Workspace = { source: { start: 0, end }, groups, order, firstEdit: { order, deleted: [] }, clipMap, paragraphs };
  return { workspace, marks, placements };
}

/** Projects source buckets onto the same kept ranges used by the player. */
export function arrangeWaveform(
  peaks: number[],
  sourceDuration: number,
  spans: { start: number; end: number }[],
  buckets = peaks.length,
): number[] {
  const total = spans.reduce((sum, span) => sum + span.end - span.start, 0);
  if (!total || !sourceDuration || !peaks.length || buckets < 1) return [];
  let current = 0;
  let elapsed = 0;
  return Array.from({ length: buckets }, (_, index) => {
    const point = (index + 0.5) * total / buckets;
    while (current < spans.length - 1 && point >= elapsed + spans[current].end - spans[current].start) {
      elapsed += spans[current].end - spans[current].start;
      current++;
    }
    const source = spans[current].start + point - elapsed;
    const sourceIndex = Math.floor(source / sourceDuration * peaks.length);
    return peaks[sourceIndex] ?? 0;
  });
}

export type WaveRange = { start: number; end: number };

export type WaveEdit = {
  revision: number;
  audioRevision?: number;
  sampleRate: number;
  sampleCount: number;
  kept: WaveRange[];
  mutes: { source: WaveRange; stream: number; keepStreams: number[] }[];
  canUndo: boolean;
  canRedo: boolean;
};

export type TextDeleteSlice = { id: string; text: string; from: number; to: number };
export type PendingTextDelete = {
  key: string;
  anchor: string;
  text: string;
  selection: readonly TextDeleteSlice[];
  committing: boolean;
};

export type WaveActions = {
  revision: number;
  range?: WaveRange;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  status: string;
  select(range?: WaveRange): void;
  remove(): void;
  removedWords?: ReadonlySet<string>;
  deleteWords?(ids: string[]): void;
  deleteText?(selection: TextDeleteSlice[]): void;
  pendingDeletes?: readonly PendingTextDelete[];
  deleteError?: string;
  cancelDelete?(key: string): void;
  restoreMove?(id: string): Promise<void>;
  restoreDelete?(id: string, selection?: { start: number; end: number }): Promise<void>;
  moveWords?(ids: string[], before: string | undefined, chapter: boolean): Promise<boolean> | void;
  mute(stream: number, keep: number[]): void;
  undo(): void;
  redo(): void;
  export(): void;
};
