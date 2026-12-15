import { describe, expect, it } from "vitest";
import { placeReview } from "./reviewPlacement";

const bounds = { left: 100, top: 50, width: 600, height: 450 };
const popup = { width: 320, height: 160 };
describe("正文核对浮窗定位", () => {
  it("优先放在原文上方，且贴合面板边界", () => {
    expect(placeReview(bounds, popup, { left: 110, top: 260, bottom: 290, width: 40 }))
      .toEqual({ x: 10, y: 42 });
  });
  it("上方空间不足时放在下方", () => {
    expect(placeReview(bounds, popup, { left: 390, top: 70, bottom: 95, width: 20 }))
      .toEqual({ x: 140, y: 53 });
  });
  it("拖动后限制在正文面板内", () => {
    expect(placeReview(bounds, popup, undefined, { x: 1000, y: -10 })).toEqual({ x: 272, y: 8 });
  });
});
