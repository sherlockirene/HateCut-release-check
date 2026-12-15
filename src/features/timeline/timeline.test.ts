import { expect, test } from "vitest";
import { editSpans, moveClip, reviewOffset, sliceSpans, waveFile } from "./timeline";

const clips = [
  { id: "a", start: 2, end: 4 },
  { id: "b", start: 4, end: 7 },
  { id: "c", start: 7, end: 10 },
];

test("删除略过源片段，调序保留新顺序，删除位置保留试听接缝", () => {
  const state = { order: ["c", "b", "a"], deleted: ["b"] };
  expect(editSpans(clips, state)).toEqual([{ start: 7, end: 10 }, { start: 2, end: 4 }]);
  expect(reviewOffset(clips, state, "b")).toBe(3);
  expect(sliceSpans(editSpans(clips, state), 2, 4)).toEqual([
    { start: 9, end: 10 }, { start: 2, end: 3 },
  ]);
  expect(moveClip(state.order, "a", -1)).toEqual(["c", "a", "b"]);
});

test("相邻保留区间合并，风险留音仍计入剪后时长", () => {
  expect(editSpans(clips, { order: ["a", "b", "c"], deleted: [] })).toEqual([{ start: 2, end: 10 }]);
});

test("WAV 包含按新版顺序写入的 PCM 数据", () => {
  const bytes = new DataView(waveFile([new Float32Array([0.25, -0.25])], 8000));
  expect(bytes.getUint32(24, true)).toBe(8000);
  expect(bytes.getUint32(40, true)).toBe(4);
  expect(bytes.getInt16(44, true)).toBe(8191);
  expect(bytes.getInt16(46, true)).toBe(-8192);
});
