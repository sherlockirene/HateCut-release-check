import { expect, test } from "vitest";
import type { MainSequenceDocument } from "../../../shared/mainSequence";
import { projectCueAlignment } from "./cueAlignment";

test("projects a source failure to each occurrence while an active attempt takes precedence", () => {
  const document: MainSequenceDocument = {
    sequenceId: "main", revision: 1, canUndo: false, canRedo: false,
    timeline: { sampleRate: 48000, sampleCount: 4, clips: [
      { id: "first", sourceId: "asset", stream: 1, timelineStartFrame: 0, timelineEndFrame: 2 },
      { id: "copy", sourceId: "asset", stream: 1, timelineStartFrame: 2, timelineEndFrame: 4 },
    ] },
    words: [
      { id: "x", clipId: "first", wordId: "cue", text: "一句", partial: false, startFrame: 0, endFrame: 1 },
      { id: "y", clipId: "copy", wordId: "cue", text: "一句", partial: false, startFrame: 2, endFrame: 3 },
      { id: "z", clipId: "copy", wordId: "aligned", text: "已", partial: false, startFrame: 3, endFrame: 4, characterTimed: true },
    ],
  };
  const issue = { cueId: "cue", assetId: "asset", stream: 1, state: "review" as const, reason: "时间超出" };
  const result = projectCueAlignment(document, [], [issue], new Set(["x"]));
  expect([...result.values()].map(({ state }) => state)).toEqual(["aligning", "review"]);
  expect(result.get("y")?.reason).toBe("时间超出");
});
