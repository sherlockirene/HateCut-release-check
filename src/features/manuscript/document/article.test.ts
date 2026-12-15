import { expect, test } from "vitest";
import { interval, moveSelection, pasteSelection, sourceId, changesMoveOrder, contiguousMoveRange } from "./article";

test("反向划选按文稿顺序选择完整语句或段落", () => {
  expect(interval(["a", "b", "c", "d"], ["c", "d"], ["a"])).toEqual(["a", "b", "c", "d"]);
});

test("移动时保留选区内部顺序，并避免拖到自身造成覆盖", () => {
  const order = ["a", "b", "c", "d"];
  expect(moveSelection(order, ["c", "b"], "a")).toEqual(["b", "c", "a", "d"]);
  expect(moveSelection(order, ["b", "c"], "c")).toBe(order);
});

test("粘贴复制独立的出现位置，仍引用原音频单元", () => {
  const order = pasteSelection(["a", "b"], ["a", "b~1"], "a", 2);
  expect(order).toEqual(["a", "a~2", "b~3", "b"]);
  expect(sourceId("b~3")).toBe("b");
});

test("only accepts a drop that changes the order of a contiguous selection", () => {
  expect([0, 1, 2, 3, 4, 5].filter((before) => changesMoveOrder(1, 3, before))).toEqual([0, 5]);
});

test("resolves the same contiguous source range for dragging and keyboard cut", () => {
  const indexes = new Map([["a", 0], ["b", 1], ["c", 2], ["d", 3]]);
  expect(contiguousMoveRange(indexes, ["b", "c"])).toEqual({ first: 1, last: 2 });
  expect(contiguousMoveRange(indexes, ["a", "c"])).toBeUndefined();
  expect(contiguousMoveRange(indexes, ["b", "b", "d"])).toBeUndefined();
  expect(contiguousMoveRange(indexes, ["unknown"])).toBeUndefined();
});
