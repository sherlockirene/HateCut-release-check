import { expect, it } from "vitest";
import { reviewTraces } from "./traceEntries";

it("keeps one item per move or deletion and prefers the deleted words over a warning", () => {
  const list = reviewTraces([
    { kind: "move_origin", frame: 2, text: "移动的话", moveId: "m" },
    { kind: "delete_partial", frame: 3, text: "警告", deleteId: "d" },
    { kind: "delete", frame: 3, text: "删掉的话", deleteId: "d" },
    { kind: "move", frame: 5, text: "移动的话", moveId: "m" },
    { kind: "delete", frame: 7, text: "旧痕迹", id: "legacy-4" },
  ]);
  expect(list.map(({ id, text }) => [id, text])).toEqual([
    ["d", "删掉的话"], ["m", "移动的话"], ["legacy-4", "旧痕迹"],
  ]);
});
