import { expect, test } from "vitest";
import { selectionSlices } from "./useTextSelection";
import { manualMark } from "../annotations/useManuscriptAnnotation";

test("保留精确选区，只将部分命中的句子标成局部选区", () => {
  const slices = [{ id: "a", text: "甲乙", from: 1, to: 2 }, { id: "b", text: "丙", from: 0, to: 1 }];
  const exact = selectionSlices(["a", "b"], id => id, slices);
  expect(exact.all).toEqual(slices);
  expect(exact.partial).toEqual([slices[0]]);
  expect(selectionSlices(["a"], () => "甲乙", [])).toEqual({
    all: [{ id: "a", text: "甲乙", from: 0, to: 2 }], partial: [],
  });
});

test("人工标记按源文字去重，跳过已占用编号并保留用户说明", () => {
  const serial = { current: 1 };
  const first = manualMark(serial, [], ["a"], "quote", "");
  serial.current = 1;
  expect(manualMark(serial, [first], ["b", "a~2", "a"], "quote", "  理由  ")).toEqual({
    id: "manual-2", type: "quote", origin: "user", note: "理由", anchor: { scope: "source", ids: ["b", "a"] },
  });
});
