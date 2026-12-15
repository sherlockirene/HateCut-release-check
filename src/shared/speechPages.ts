import type { MainSequenceDocument, MainSequenceWord } from "./mainSequence";
import type { ManuscriptClip, Workspace } from "./workspace";
import { fileName, type MediaAsset } from "./multitrack";

// Native plain transcripts use one paragraph per absolute 20s source window.
// Keep a complete, immutable lookup/playback model, irrespective of visibility.
// A replacement clones only touched ID buckets; it never retains a parent page tree.
type Row = { clip: ManuscriptClip; word: MainSequenceWord; paragraph: string };
export type SpeechPage = { number: number; rows: Row[] };
type Index = {
  sampleRate: number;
  pages: SpeechPage[];
  buckets: Map<string, Row>[];
  order: string[];
  clips: ManuscriptClip[];
  untimed: MainSequenceWord[];
};
const indexes = new WeakMap<MainSequenceWord[], Index>();
const slot = (id: string) => {
  let h = 0;
  for (let i = 0; i < id.length; ++i) h = ((h << 5) - h + id.charCodeAt(i)) | 0;
  return h & 2047;
};
const simple = (w: MainSequenceWord) =>
  w.sourceStartFrame != null && !w.partial && !w.cutBefore && !w.heading && !w.paragraphStart && !w.paragraphJoin;

function pageNumber(w: MainSequenceWord, rate: number) {
  return Math.floor(w.sourceStartFrame! / (rate * 20));
}

function pageFor(number: number, words: MainSequenceWord[], rate: number): SpeechPage {
  return { number, rows: words.map(word => ({
    word, paragraph: words[0].id,
    clip: { id: word.id, group: 0, text: word.text, start: word.startFrame / rate, end: word.endFrame / rate,
      characterTimed: word.characterTimed, emotion: word.emotion && { ...word.emotion, occurrence: word.occurrence ?? word.clipId } },
  })) };
}

function index(sampleRate: number, pages: SpeechPage[], base?: Index, dirty?: Set<number>): Index | undefined {
  const buckets = base ? base.buckets.slice() : Array.from({ length: 2048 }, () => new Map<string, Row>());
  const writable = (id: string) => {
    const i = slot(id);
    if (base && buckets[i] === base.buckets[i]) buckets[i] = new Map(buckets[i]);
    return buckets[i];
  };
  // Copy the flat arrays of references once. The actual clips, lookup
  // entries, text and anchors outside dirty pages stay reference-identical.
  const clips = base?.clips.slice() ?? [], order = base?.order.slice() ?? [];
  const untimed = base?.untimed.filter(w => !dirty!.has(pageNumber(w, base.sampleRate))) ?? [];
  if (base) {
    let offset = base.clips.length;
    for (let i = base.pages.length - 1; i >= 0; --i) {
      const page = base.pages[i];
      offset -= page.rows.length;
      if (!dirty!.has(page.number)) continue;
      clips.splice(offset, page.rows.length);
      order.splice(offset, page.rows.length);
      for (const { word } of page.rows) writable(word.id).delete(word.id);
    }
  }
  let offset = 0;
  for (const page of pages) {
    if (!base || dirty!.has(page.number)) {
      const replacements: ManuscriptClip[] = [];
      for (const row of page.rows) {
        const { word, clip } = row;
        const bucket = writable(word.id);
        if (bucket.has(word.id)) return;
        bucket.set(word.id, row);
        if (!word.characterTimed) untimed.push(word);
        replacements.push(clip);
      }
      clips.splice(offset, 0, ...replacements);
      order.splice(offset, 0, ...replacements.map(clip => clip.id));
    }
    offset += page.rows.length;
  }
  if (base) untimed.sort((a, b) => a.startFrame - b.startFrame);
  return { sampleRate, pages, buckets, order, clips, untimed };
}

export function updateSpeechPages(previous: MainSequenceDocument, document: MainSequenceDocument, touched: Set<number>) {
  const base = indexes.get(previous.words);
  if (!base) return true; // Initial projection not mounted, or a structured document.
  const rate = document.timeline.sampleRate;
  const words = document.words;
  const pages = base.pages.filter(page => !touched.has(page.number));
  for (const number of touched) {
    let start = 0, end = words.length;
    while (start < end) {
      const mid = (start + end) >>> 1;
      if (pageNumber(words[mid], rate) < number) start = mid + 1;
      else end = mid;
    }
    end = start;
    while (end < words.length && pageNumber(words[end], rate) === number) {
      if (!simple(words[end])) return false;
      end++;
    }
    if (end - start > 4096) return false;
    if (end > start) pages.push(pageFor(number, words.slice(start, end), rate));
  }
  pages.sort((a, b) => a.number - b.number);
  const next = index(rate, pages, base, touched);
  if (!next) return false;
  indexes.set(words, next);
  return true;
}

export function speechWorkspace(document: MainSequenceDocument, assets: MediaAsset[]): Workspace | undefined {
  const { timeline: { clips, sampleRate: rate, sampleCount }, words } = document;
  if (clips.length !== 1 || document.marks?.length || document.editTraces?.some(t => t.kind !== "insert")) return;
  let data = indexes.get(words);
  if (!data) {
    if (!words.length || !words.every(simple)) return;
    const pages: SpeechPage[] = [];
    for (let start = 0; start < words.length;) {
      const number = pageNumber(words[start], rate);
      let end = start + 1;
      while (end < words.length && pageNumber(words[end], rate) === number) end++;
      if (end - start > 4096) return;
      pages.push(pageFor(number, words.slice(start, end), rate));
      start = end;
    }
    data = index(rate, pages);
    if (!data) return;
    indexes.set(words, data);
  }
  const { buckets, order, clips: cues, pages, untimed } = data;
  const lookup = (id: string) => buckets[slot(id)].get(id);
  const asset = assets.find(a => a.id === clips[0].sourceId);
  return {
    source: { start: 0, end: sampleCount / rate },
    groups: cues.length ? [{ id: 0, start: cues[0].start, label: asset ? fileName(asset.path) : clips[0].id }] : [],
    order, firstEdit: { order, deleted: [] },
    clipMap: { get: id => lookup(id)?.clip, values: () => cues.values() },
    paragraphs: { get: id => lookup(id)?.paragraph },
    editTraces: { before: new Map(), trailing: [] },
    speech: { pages, cues, untimed, get: id => lookup(id)?.word },
  };
}
