import { expect, it } from "vitest";
import { groupEmotions } from "./emotions";

it("shows an annotation once per contiguous occurrence and skips deleted text", () => {
  const label = { id: "source", emotion: "happy", stream: 0, model: "Test", startUs: 0, endUs: 100 } as const;
  const clips = new Map([
    ["a", { emotion: label }],
    ["b", { emotion: label }],
    ["deleted", { emotion: label }],
    ["c", { emotion: { ...label, occurrence: "second" } }],
  ]);
  const groups = groupEmotions(["a", "b", "deleted", "c"], (id) => clips.get(id)?.emotion, new Set(["deleted"]));
  expect(groups.map(({ ids }) => ids)).toEqual([["a", "b"], ["c"]]);
});
