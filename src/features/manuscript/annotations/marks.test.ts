import { expect, test } from "vitest";
import { contentIssue, findMarks, type Mark } from "./marks";

const marks: Mark[] = [
  { id: "m1", type: "filler", origin: "agent", anchor: { scope: "source", ids: ["a"] } },
  { id: "m2", type: "quote", origin: "user", anchor: { scope: "source", ids: ["b"] } },
  { id: "m3", type: "chapter", origin: "user", anchor: { scope: "sequence", ids: ["a", "b"] } },
];

test("预设和来源筛出同一标记的各个出现位置", () => {
  const order = ["a", "b", "a~1"];
  expect(findMarks(marks, order, { preset: "speech_cleanup", origin: "agent" }).map((hit) => hit.ids))
    .toEqual([["a"], ["a~1"]]);
  expect(findMarks(marks, order, { preset: "speech_cleanup", origin: "user" })).toEqual([]);
  expect(findMarks(marks, order, { preset: "rough_cut" }).map((hit) => hit.ids))
    .toEqual([["a", "b"]]);
});

test("人工标记按固定字典校验类型和必填理由", () => {
  expect(contentIssue("unlisted_type", "")).toBeTruthy();
  expect(contentIssue("compress", "  ")).toContain("理由");
  expect(contentIssue("filler", "")).toBe("");
});
