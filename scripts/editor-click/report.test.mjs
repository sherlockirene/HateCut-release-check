import { expect, test } from "vitest";
import { groups, summary } from "./report.mjs";

test("click stats never add native CLI time or double-count nested work", () => {
  const update = { initial: 71920, phase: "decode", kind: "sidebar", saved: 4, response: 7,
    start: 10, down: 41, handler: 44, active: 50, committed: 52, frame: 66, textFrame: 74,
    parse: 30, script: 42, layout: 8, native: { documentMs: 900 } };
  expect(summary([update])).toMatchObject({
    n: 1, overlap: 1, toDown: [31, 31, 31], toHandler: [34, 34, 34],
    afterHandler: [22, 22, 22], toFrame: [56, 56, 56],
    saveFrame: [70, 70, 70], responseFrame: [67, 67, 67],
    parse: [30, 30, 30], cliDocument: [900, 900, 900],
  });
  expect(summary([{ ...update, start: 52 }]).overlap).toBe(0);
});

test("separates controls, manuscript size and idle samples; nearest rank quantiles", () => {
  const idle = { initial: 240, phase: "idle", kind: "tasks", start: 50, frame: 51 };
  const rows = Array.from({ length: 20 }, (_, i) => ({ ...idle, frame: 70 - i }));
  const result = groups([...rows, { ...idle, initial: 71920 }, { ...idle, kind: "sidebar" },
    { ...idle, phase: "decode", response: 45, committed: 61 }]);
  expect(Object.keys(result)).toHaveLength(4);
  expect(result["240:idle:tasks"]).toMatchObject({ n: 20, overlap: 0, toFrame: [10, 19, 20] });
  expect(result["240:idle:tasks"]).not.toHaveProperty("cliDocument");
  expect(result["240:decode:tasks"].overlap).toBe(1);
});
