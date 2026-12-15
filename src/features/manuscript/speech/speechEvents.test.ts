import { expect, test } from "vitest";
import { updateActiveAlignments, type AlignmentEvent } from "./speechEvents";

const target = { assetId: "asset", stream: 1, chunk: 3, intervals: [{ startUs: 0, endUs: 500 }] };
const start: AlignmentEvent = { ...target, phase: "alignStarted" };

test("shows a real model attempt and stops as soon as it completes", () => {
  const running = updateActiveAlignments([], start);
  expect(running).toHaveLength(1);
  expect(updateActiveAlignments(running, { ...target, phase: "alignFinished", success: true })).toEqual([]);
});

test("removes a failed attempt while leaving the other active work", () => {
  const other: AlignmentEvent = { ...start, chunk: 4 };
  const both = updateActiveAlignments(updateActiveAlignments([], start), other);
  expect(updateActiveAlignments(both, { ...target, phase: "alignFinished", success: false })).toEqual([other]);
});
