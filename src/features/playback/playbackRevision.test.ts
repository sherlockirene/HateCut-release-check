import { expect, test } from "vitest";
import { auditionStartPosition, rebaseAuditionPosition } from "../../shared/multitrack";

test("old revision audio keeps its source position on the current edited timeline", () => {
  const old = [{ start: 0, end: 500 }, { start: 1000, end: 2400 }];
  const current = [{ start: 0, end: 300 }, { start: 1100, end: 2400 }];
  expect(rebaseAuditionPosition(200, old, current)).toBe(200);
  expect(rebaseAuditionPosition(400, old, current)).toBe(300);
  expect(rebaseAuditionPosition(550, old, current)).toBe(300);
  expect(rebaseAuditionPosition(800, old, current)).toBe(500);
  expect(rebaseAuditionPosition(1900, old, current)).toBe(1600);
});

test("a seek on a stale timeline starts at the same source position in the new version", () => {
  const previous = { sampleRate: 1000, sampleCount: 1500, kept: [{ start: 0, end: 1500 }] };
  const current = { sampleRate: 1000, sampleCount: 900, kept: [{ start: 600, end: 1500 }] };
  expect(auditionStartPosition(900_000, previous, current)).toBe(300_000);
  expect(auditionStartPosition(100_000, previous, current)).toBe(0);
  expect(auditionStartPosition(1_500_000, previous, current)).toBeUndefined();
});

test("editor displays the auditioned version beside the current version", async () => {
  const { createElement } = await import("react");
  const { renderToStaticMarkup } = await import("react-dom/server");
  const { default: App } = await import("../editor/App");
  const noop = () => {};
  const html = renderToStaticMarkup(createElement(App, {
    sourceTrack: {
      name: "夹具", track: 0, tracks: [], position: 10, duration: 40, playing: true, error: "",
      play: noop, seek: noop, select: noop,
      auditionVersion: { playing: 3, current: 4 },
    },
  }));
  expect(html).toContain("试听音频版本 3 · 当前版本 4");
});
