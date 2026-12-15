import { expect, test } from "vitest";
import { alignmentWordRanges } from "./alignmentRanges";
import type { MainSequenceDocument } from "../../../shared/mainSequence";

test("uses the active source stream and includes only visible-in-sequence, unaligned words", () => {
  const document: MainSequenceDocument = {
    sequenceId: "main", revision: 1, canUndo: false, canRedo: false,
    timeline: { sampleRate: 48000, sampleCount: 9600, clips: [
      { id: "left", sourceId: "asset", stream: 1, timelineStartFrame: 0, timelineEndFrame: 4800, sourceStartFrame: 4800, sourceEndFrame: 9600 },
      { id: "right", sourceId: "asset", stream: 2, timelineStartFrame: 4800, timelineEndFrame: 9600, sourceStartFrame: 4800, sourceEndFrame: 9600 },
    ] },
    words: [
      { id: "precise", clipId: "left", text: "早", partial: false, startFrame: 0, endFrame: 2400, characterTimed: true },
      { id: "match", clipId: "left", text: "下一句", partial: false, startFrame: 2400, endFrame: 4800 },
      { id: "other", clipId: "right", text: "另一轨", partial: false, startFrame: 4800, endFrame: 9600 },
    ],
  };
  expect(alignmentWordRanges(document, [], [{ assetId: "asset", stream: 1, intervals: [{ startUs: 100000, endUs: 200000 }] }]))
    .toEqual([{ first: "match", last: "match" }]);
  expect(alignmentWordRanges(document, [], [{
    assetId: "asset", stream: 1, intervals: [{ startUs: 100000, endUs: 200000 }], includeAligned: true,
  }])).toEqual([{ first: "precise", last: "match" }]);
});
