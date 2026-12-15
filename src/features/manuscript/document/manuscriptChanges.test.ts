import { expect, it } from "vitest";
import type { MainSequenceDocument, MainSequenceWord } from "../../../shared/mainSequence";
import { applyManuscriptChanges, rebaseMainPosition, type ManuscriptChange } from "./manuscriptChanges";

const word = (index: number): MainSequenceWord => ({
  id: String(index), clipId: "original", wordId: String(index), text: "字",
  sourceStartFrame: index, sourceEndFrame: index + 1, startFrame: index, endFrame: index + 1, partial: false,
});
const clip = (id: string, from: number, to: number, start: number) => ({
  id, occurrence: "original", sourceId: "a", sourceStartFrame: from, sourceEndFrame: to,
  timelineStartFrame: start, timelineEndFrame: start + to - from,
});
const initial: MainSequenceDocument = { sequenceId: "main", change: 1, revision: 1, audioRevision: 1,
  canUndo: false, canRedo: false, timeline: { sampleRate: 48000, sampleCount: 40000, clips: [clip("original", 0, 40000, 0)] },
  words: Array.from({ length: 40000 }, (_, index) => word(index)),
};
const cut: ManuscriptChange = { baseChange: 1, change: 2, revision: 2, audioRevision: 2,
  canUndo: true, canRedo: false, timeline: { sampleRate: 48000, sampleCount: 39999,
    clips: [clip("left", 0, 10, 0), clip("right", 11, 40000, 10)] },
  words: [{ ...word(9), clipId: "left" }, { ...word(11), clipId: "right" }], remove: ["9", "10", "11"],
  editTraces: [{ frame: 10, kind: "delete", text: "字" }],
};

it("applies a local text cut and its undo on a 40,000-word document with stable source anchors", () => {
  const applied = applyManuscriptChanges(initial, [cut])!;
  expect(applied.words).toHaveLength(39999);
  expect(applied.words[10]).toMatchObject({
    id: "11", clipId: "right", startFrame: 10, sourceStartFrame: 11,
    cutBefore: { frame: 10, skippedFrames: 1 },
  });
  expect(applied.words[applied.words.length - 1]).toMatchObject({ id: "39999", startFrame: 39998, sourceStartFrame: 39999 });
  const undo = { ...cut, baseChange: 2, change: 3, revision: 3, audioRevision: 3, timeline: initial.timeline,
    words: [word(9), word(10), word(11)], remove: ["9", "11"], editTraces: [] };
  const restored = applyManuscriptChanges(applied, [undo])!;
  expect(restored.words.map(({ id, startFrame }) => [id, startFrame])).toEqual(initial.words.map(({ id, startFrame }) => [id, startFrame]));
  expect(applyManuscriptChanges(initial, [undo])).toBeUndefined();
  expect(applyManuscriptChanges(applied, [cut])).toBe(applied);
});

it("rebases the cursor to the same source sample and lands at the next source sample inside a cut", () => {
  expect(rebaseMainPosition(300, initial.timeline, cut.timeline)).toBe(271);
  expect(rebaseMainPosition(208, initial.timeline, cut.timeline)).toBe(208);
  expect(rebaseMainPosition(271, cut.timeline, initial.timeline)).toBe(292);
});
