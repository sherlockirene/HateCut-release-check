import { describe, expect, it } from "vitest";
import { rangeWithPoint, dragSelection, rulerTicks, timeAtPointer, zoomAround, wheelZoom } from "./timelineGestures";

describe("timeline gestures", () => {
  it("reads the time on a horizontally scrolled ruler and clamps both ends", () => {
    expect(timeAtPointer(100, { left: -900, width: 2000 }, 400)).toBe(200);
    expect(timeAtPointer(-1000, { left: -900, width: 2000 }, 400)).toBe(0);
    expect(timeAtPointer(1200, { left: -900, width: 2000 }, 400)).toBe(400);
  });

  it("ignores click jitter and supports both directions of drag", () => {
    expect(dragSelection(100, 103, 10, 12)).toBeUndefined();
    expect(dragSelection(100, 150, 10, 12)).toEqual({ start: 10, end: 12 });
    expect(dragSelection(150, 100, 12, 10)).toEqual({ start: 10, end: 12 });
    expect(dragSelection(150, 100, 0, 0)).toBeUndefined();
  });

  it("zooms in finer steps around a fixed time, clamped to the canvas", () => {
    expect(zoomAround(2, 1.25, 500, 400, 100)).toEqual({ scale: 2.5, scroll: 525 });
    expect(zoomAround(1.25, 0.8, 500, 125, 100)).toEqual({ scale: 1, scroll: 0 });
    expect(zoomAround(128, 1.25, 500, 64_000, 500)).toEqual({ scale: 128, scroll: 63_500 });
    expect(wheelZoom(100, 0)).toBeCloseTo(1 / wheelZoom(-100, 0));
    expect(wheelZoom(3, 1)).toBe(wheelZoom(48, 0));
  });

  it("places readable absolute ruler ticks only near the visible window", () => {
    expect(rulerTicks(100, 1000, 490, 270)).toEqual([50, 60, 70]);
    expect(rulerTicks(18_000, 128_000, 64_000, 1000)[0]).toBe(9000);
    expect(rulerTicks(0, 1000, 0, 1000)).toEqual([]);
  });
});

describe("selection marks", () => {
  it("uses the first mark for both endpoints and preserves the opposite endpoint while valid", () => {
    expect(rangeWithPoint(undefined, 10, "start")).toEqual({ start: 10, end: 10 });
    expect(rangeWithPoint({ start: 10, end: 10 }, 15, "end")).toEqual({ start: 10, end: 15 });
    expect(rangeWithPoint({ start: 10, end: 15 }, 12, "start")).toEqual({ start: 12, end: 15 });
  });

  it("collapses a crossed range at the newly set point", () => {
    expect(rangeWithPoint({ start: 10, end: 15 }, 20, "start")).toEqual({ start: 20, end: 20 });
    expect(rangeWithPoint({ start: 10, end: 15 }, 5, "end")).toEqual({ start: 5, end: 5 });
  });
});
