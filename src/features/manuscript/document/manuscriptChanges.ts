import type { ManuscriptChange, MainSequenceClip, MainSequenceDocument, MainSequenceWord } from "../../../shared/mainSequence";
import { updateSpeechPages } from "../../../shared/speechPages";
import type { Mark } from "../annotations/marks";

export type { ManuscriptChange, ManuscriptFeed } from "../../../shared/mainSequence";
type Timeline = MainSequenceDocument["timeline"];

const occurrence = (clip: MainSequenceClip) => clip.occurrence ?? clip.id;

function clipsByOccurrence(timeline: Timeline) {
  const groups = new Map<string, MainSequenceClip[]>();
  for (const clip of timeline.clips) {
    const key = occurrence(clip);
    const siblings = groups.get(key);
    if (siblings) siblings.push(clip);
    else groups.set(key, [clip]);
  }
  for (const clips of groups.values()) clips.sort((a, b) => (a.sourceStartFrame ?? 0) - (b.sourceStartFrame ?? 0));
  return groups;
}

function clipAtSource(clips: MainSequenceClip[], frame: number) {
  let from = 0, to = clips.length;
  while (from < to) {
    const middle = (from + to) >>> 1;
    if ((clips[middle].sourceEndFrame ?? 0) > frame) to = middle;
    else from = middle + 1;
  }
  return clips[from];
}

// The native writer emits complete old/new word spans only for an unchanged,
// unambiguous occurrence. Validate the exact removal IDs and both neighbours
// before accepting any of the records. Gaps or unknown shapes force a snapshot.
function applySpeech(document: MainSequenceDocument, changes: ManuscriptChange[]): MainSequenceDocument | undefined {
  const { timeline } = document;
  const [clip] = timeline.clips;
  if (timeline.clips.length !== 1 || document.marks?.length || clip.sourceStartFrame == null ||
      !Number.isSafeInteger(timeline.sampleRate) || timeline.sampleRate <= 0) return;
  let words = document.words;
  const touched = new Set<number>();
  const offset = clip.timelineStartFrame - clip.sourceStartFrame;
  const touch = (word: MainSequenceWord) => touched.add(Math.floor(word.sourceStartFrame! / (timeline.sampleRate * 20)));
  for (const change of changes) {
    const scope = change.speech!;
    if (change.audioRevision !== document.audioRevision || change.marks?.length || change.words.length > 512 || change.remove.length > 512 ||
        change.timeline.sampleRate !== timeline.sampleRate || change.timeline.sampleCount !== timeline.sampleCount ||
        change.timeline.clips.length !== 1 || change.editTraces?.some(t => t.kind !== "insert") || document.editTraces?.some(t => t.kind !== "insert")) return;
    const other = change.timeline.clips[0];
    if (clip.id !== other.id || clip.sourceId !== other.sourceId || clip.stream !== other.stream ||
        occurrence(clip) !== occurrence(other) || clip.sourceStartFrame !== other.sourceStartFrame ||
        clip.sourceEndFrame !== other.sourceEndFrame || clip.timelineStartFrame !== other.timelineStartFrame ||
        clip.timelineEndFrame !== other.timelineEndFrame) return;
    if (scope.clipId === null) {
      if (change.words.length || change.remove.length) return;
      continue;
    }
    const { fromFrame: from, toFrame: to } = scope;
    if (clip.id !== scope.clipId || clip.sourceId !== scope.assetId || (clip.stream != null && clip.stream !== scope.stream) ||
        !Number.isSafeInteger(from) || !Number.isSafeInteger(to) || from >= to ||
        from < clip.sourceStartFrame || to > (clip.sourceEndFrame ?? 0)) return;
    let i = 0, end = words.length;
    while (i < end) {
      const middle = (i + end) >>> 1;
      if (words[middle].endFrame <= from + offset) i = middle + 1;
      else end = middle;
    }
    const right = i + change.remove.length;
    if ((words[right]?.startFrame ?? Infinity) < to + offset) return;
    for (let k = i; k < right; k++) {
      const w = words[k];
      if (!w || w.id !== change.remove[k - i] || w.startFrame < from + offset ||
          w.endFrame > to + offset || w.sourceStartFrame == null) return;
      touch(w);
    }
    let last = from + offset;
    for (const w of change.words) {
      if (w.partial || w.clipId !== clip.id || w.startFrame < last || w.endFrame <= w.startFrame ||
          w.endFrame > to + offset || w.sourceStartFrame !== w.startFrame - offset || w.sourceEndFrame !== w.endFrame - offset) return;
      last = w.endFrame;
      touch(w);
    }
    if (words === document.words) words = words.slice();
    words.splice(i, change.remove.length, ...change.words);
  }
  const { change, revision, canUndo, canRedo, desktopCanUndo, desktopCanRedo } = changes[changes.length - 1];
  const next = { ...document, words, change, revision, canUndo, canRedo, desktopCanUndo, desktopCanRedo,
    timeline: changes[changes.length - 1].timeline };
  if (words !== document.words && !updateSpeechPages(document, next, touched)) return;
  return next;
}

export function applyManuscriptChanges(document: MainSequenceDocument, changes: ManuscriptChange[]) {
  const unseen = changes.filter((change) => change.change > (document.change ?? -1));
  if (!unseen.length) return document;
  let sequence = document.change;
  for (const change of unseen) {
    if (change.baseChange !== sequence || change.change !== change.baseChange + 1) return undefined;
    sequence = change.change;
  }

  if (unseen.every(change => change.speech)) return applySpeech(document, unseen);
  if (unseen.some(change => change.speech)) return undefined; // Editing or undo mixed with a speech feed.
  const wordsById = new Map(document.words.map((word) => [word.id, word]));
  const originalClips = new Map(document.timeline.clips.map((clip) => [clip.id, occurrence(clip)]));
  const marks = new Map((document.marks ?? []).map((mark) => [mark.id, { mark, ids: new Set(mark.anchor.ids) }]));
  for (const change of unseen) {
    const removed = new Set(change.remove);
    for (const id of removed) wordsById.delete(id);
    for (const { ids } of marks.values()) for (const id of removed) ids.delete(id);
    const roots = new Map(change.timeline.clips.map((clip) => [clip.id, occurrence(clip)]));
    for (const word of change.words) {
      const root = word.occurrence ?? roots.get(word.clipId);
      if (!root) return undefined;
      wordsById.set(word.id, word.occurrence ? word : { ...word, occurrence: root });
    }
    for (const mark of change.marks ?? []) {
      const entry = marks.get(mark.id);
      if (entry) for (const id of mark.anchor.ids) entry.ids.add(id);
      else marks.set(mark.id, { mark, ids: new Set(mark.anchor.ids) });
    }
  }

  const { timeline } = unseen[unseen.length - 1];
  const clips = clipsByOccurrence(timeline);
  const words: MainSequenceWord[] = [];
  for (const word of wordsById.values()) {
    const root = word.occurrence ?? originalClips.get(word.clipId);
    const from = word.sourceStartFrame, to = word.sourceEndFrame;
    if (!root || from === undefined || to === undefined) return undefined;
    const clip = clipAtSource(clips.get(root) ?? [], from);
    if (!clip || clip.sourceStartFrame === undefined || clip.sourceEndFrame === undefined ||
        from < clip.sourceStartFrame || to > clip.sourceEndFrame) return undefined;
    const offset = clip.timelineStartFrame - clip.sourceStartFrame;
    words.push(word.clipId === clip.id && word.startFrame === from + offset && word.endFrame === to + offset
      ? word : { ...word, clipId: clip.id, startFrame: from + offset, endFrame: to + offset });
  }
  const clipOrder = new Map(timeline.clips.map((clip, index) => [clip.id, index]));
  words.sort((a, b) => clipOrder.get(a.clipId)! - clipOrder.get(b.clipId)! || a.startFrame - b.startFrame ||
    a.endFrame - b.endFrame);
  // Match the shared projection: an empty clip can carry a pending cut into the next spoken word.
  let lastClip = -1;
  let pending: MainSequenceWord["cutBefore"] = null;
  const wordOrder = new Map<string, number>();
  for (let index = 0; index < words.length; index++) {
    const word = words[index];
    const nextClip = clipOrder.get(word.clipId)!;
    while (lastClip < nextClip) {
      const left = timeline.clips[lastClip++];
      const right = timeline.clips[lastClip];
      if (left) {
        const same = left.sourceId === right.sourceId && left.stream === right.stream;
        if (!same || left.sourceEndFrame !== right.sourceStartFrame) {
          const skip = (right.sourceStartFrame ?? 0) - (left.sourceEndFrame ?? 0);
          pending = { frame: right.timelineStartFrame, skippedFrames: same && skip > 0 ? skip : null };
        }
      }
    }
    if (word.cutBefore?.frame !== pending?.frame || word.cutBefore?.skippedFrames !== pending?.skippedFrames) {
      words[index] = { ...word, cutBefore: pending };
    }
    pending = null;
    wordOrder.set(word.id, index);
  }
  const projectedMarks: Mark[] = [];
  for (const { mark, ids } of marks.values()) {
    if (!ids.size) continue;
    projectedMarks.push({ ...mark, anchor: { ...mark.anchor, ids: [...ids].sort((a,b) => wordOrder.get(a)! - wordOrder.get(b)!) } });
  }
  projectedMarks.sort((a, b) => a.id < b.id ? -1 : Number(a.id > b.id));
  const { baseChange: _baseChange, remove: _remove, ...metadata } = unseen[unseen.length - 1];
  return { ...document, ...metadata, words, marks: projectedMarks };
}

export function rebaseMainPosition(positionUs: number, old: Timeline, next: Timeline) {
  const oldFrame = Math.round(positionUs * old.sampleRate / 1_000_000);
  const nextUs = (frame: number) => Math.round(frame * 1_000_000 / next.sampleRate);
  const byOccurrence = clipsByOccurrence(next);
  const first = old.clips.findIndex((clip) => oldFrame < clip.timelineEndFrame);
  if (first < 0) return nextUs(next.sampleCount);
  for (let index = first; index < old.clips.length; index++) {
    const clip = old.clips[index];
    const sourceFrame = (clip.sourceStartFrame ?? 0) + Math.max(0, oldFrame - clip.timelineStartFrame);
    const kept = clipAtSource(byOccurrence.get(occurrence(clip)) ?? [], sourceFrame);
    if (kept) return nextUs(kept.timelineStartFrame + Math.max(0, sourceFrame - (kept.sourceStartFrame ?? 0)));
  }
  return nextUs(next.sampleCount);
}
