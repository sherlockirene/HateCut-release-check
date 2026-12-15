import { expect, test } from "vitest";
import { placeSelectionTools } from "./SelectionTools";

test("选区工具优先吸附在文字正上方", () => {
  expect(placeSelectionTools(
    { left: 250, right: 350, top: 160, bottom: 181 },
    { width: 200, height: 32 }, { width: 780, height: 600 },
  )).toEqual({ left: 200, top: 120 });
});

test("紧贴窗口边缘时保持工具可点", () => {
  expect(placeSelectionTools(
    { left: 2, right: 75, top: 16, bottom: 34 },
    { width: 175, height: 32 }, { width: 360, height: 600 },
  )).toEqual({ left: 10, top: 42 });
});
