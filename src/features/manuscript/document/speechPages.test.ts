import { expect, it } from "vitest";
import { projectMainSequence, transcriptPlaybackAt, type MainSequenceDocument, type MainSequenceWord } from "../../../shared/mainSequence";
import { applyManuscriptChanges, type ManuscriptChange } from "./manuscriptChanges";

function word(n: number): MainSequenceWord {
  return { id: String(n), wordId: String(n), text: "字", startFrame: n * 10, endFrame: n * 10 + 8,
    sourceStartFrame: n * 10, sourceEndFrame: n * 10 + 8, characterTimed: true, clipId: "clip", partial: false };
}
function doc(): MainSequenceDocument {
  return {
    sequenceId: "main", revision: 2, change: 3, audioRevision: 1, canUndo: false, canRedo: false,
    words: Array.from({ length: 72000 }, (_, i) => word(i)),
    timeline: { sampleRate: 40, sampleCount: 740000, clips: [
      { id: "clip", sourceId: "asset", timelineStartFrame: 0, timelineEndFrame: 740000,
        sourceStartFrame: 0, sourceEndFrame: 740000, stream: 0 },
    ] },
  };
}
function change(base: MainSequenceDocument, start: number, remove: string[], words: MainSequenceWord[]): ManuscriptChange {
  return { timeline: base.timeline, revision: base.revision, change: base.change! + 1, baseChange: base.change!,
    audioRevision: base.audioRevision, canUndo: base.canUndo, canRedo: base.canRedo, words, remove,
    speech: { clipId: "clip", assetId: "asset", stream: 0, fromFrame: start * 10,
      toFrame: Math.max((start + remove.length) * 10, words[words.length - 1]?.endFrame ?? 0) } };
}

it("keeps untouched paragraphs, timing and lookups immutable through append, FA and punctuation", () => {
  const initial = doc();
  const previous = projectMainSequence(initial, []);
  const appended = { ...word(72000), characterTimed: false, text: "完成" };
  const coarse = applyManuscriptChanges(initial, [change(initial, 72000, [], [appended])])!;
  const provisional = projectMainSequence(coarse, []);
  expect(provisional.speech!.untimed).toEqual([appended]);
  expect(provisional.speech!.pages[899]).toBe(previous.speech!.pages[899]);
  expect(previous.speech!.get("72000")).toBeUndefined();
  const fine = change(coarse, 72000, ["72000"], [
    { ...word(72000), text: "完" }, { ...word(72001), text: "成" },
  ]);
  const punc = change(coarse, 72001, ["72001"], [{ ...word(72001), text: "成。" }]);
  punc.change++;
  punc.baseChange++;
  const updated = applyManuscriptChanges(coarse, [fine, punc])!;
  const work = projectMainSequence(updated, []);
  expect(updated.revision).toBe(initial.revision);
  expect(updated.change).toBe(6);
  expect(work.speech!.untimed).toEqual([]);
  expect(work.speech!.pages[0]).toBe(previous.speech!.pages[0]);
  expect(work.clipMap.get("71999")).toBe(previous.clipMap.get("71999"));
  expect(work.clipMap.get("72001")?.text).toBe("成。");
  expect(work.paragraphs.get("72001")).toBe("72000");
  expect(provisional.clipMap.get("72000")?.text).toBe("完成");
  expect(transcriptPlaybackAt(work.speech!.cues, 18000.26, true)).toEqual({ id: "72001", kind: "character" });
  expect(work.order.slice(-3)).toEqual(["71999", "72000", "72001"]);
  expect(applyManuscriptChanges(updated, [fine, punc])).toBe(updated);
});

it("matches a cold projection after disjoint seam deletes and same-revision replacements", () => {
  const prior = doc();
  const base = projectMainSequence(prior, []);
  const a = change(prior, 79, ["79", "80"], []);
  const b = change(prior, 35998, ["35998"], [{ ...word(35998), text: "更新" }]);
  b.change++;
  b.baseChange++;
  const after = applyManuscriptChanges(prior, [a, b])!;
  const fresh = projectMainSequence({ ...after, words: after.words.slice() }, []);
  const next = projectMainSequence(after, []);
  expect(next.order.length).toBe(fresh.order.length);
  expect(next.order.every((id, i) => id === fresh.order[i])).toBe(true);
  expect(next.paragraphs.get("81")).toBe("81");
  expect(next.clipMap.get("79")).toBeUndefined();
  expect(next.clipMap.get("35998")).toEqual(fresh.clipMap.get("35998"));
  expect(next.speech!.pages[10]).toBe(base.speech!.pages[10]);
  expect(base.clipMap.get("79")).toBeDefined();
});

it("rejects stale geometry, duplicate IDs, missing removals, sequence gaps, manual edits and foreign routes", () => {
  const initial = doc();
  projectMainSequence(initial, []);
  const patch = change(initial, 42, ["42"], [word(42)]);
  for (const invalid of [
    { ...patch, remove: ["old"] }, { ...patch, baseChange: 7 }, { ...patch, change: 5 },
    { ...patch, words: [{ ...word(42), id: "71000" }] }, { ...patch, audioRevision: 2 },
    { ...patch, speech: { ...patch.speech!, stream: 1 } },
    { ...patch, timeline: { ...initial.timeline, clips: [] } },
  ]) expect(applyManuscriptChanges(initial, [invalid])).toBeUndefined();
  const foreign = { ...patch, speech: { ...patch.speech!, stream: 1, clipId: null }, words: [], remove: [] };
  const after = applyManuscriptChanges(initial, [foreign])!;
  const history = { ...patch, baseChange: 4, change: 5, speech: undefined, audioRevision: 2 };
  expect(applyManuscriptChanges(initial, [foreign, history])).toBeUndefined();
  expect(after.change).toBe(4);
  expect(after.words).toBe(initial.words);
  expect(projectMainSequence({ ...initial, words: [{ ...word(4), paragraphStart: true }] }, []).speech).toBeUndefined();
});
