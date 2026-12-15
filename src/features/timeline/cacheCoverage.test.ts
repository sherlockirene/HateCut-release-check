import { expect, test } from "vitest";
import { projectCacheRanges } from "../../shared/multitrack";

test("shows sparse source cache only at the matching edited intervals", () => {
  const kept = [{ start: 0, end: 50 }, { start: 100, end: 180 }];
  expect(projectCacheRanges([{ start: 90, end: 140 }], kept)).toEqual([{ start: 50, end: 90 }]);
  expect(projectCacheRanges([{ start: 60, end: 90 }], kept)).toEqual([]);
  expect(projectCacheRanges([{ start: 30, end: 110 }], kept)).toEqual([{ start: 30, end: 60 }]);
});

test("time ruler positions the active and ready marks on a single cache line", async () => {
  const { createElement } = await import("react");
  const { renderToStaticMarkup } = await import("react-dom/server");
  const { default: WorkspaceTimeline } = await import("./WorkspaceTimeline");
  const noop = () => {};
  const markup = renderToStaticMarkup(createElement(WorkspaceTimeline, {
    duration: 100, cursor: 88, levels: [], expanded: true, auditioning: false,
    onSelect: noop, onSolo: noop, onSeek: noop,
    tracks: {
      name: "夹具", track: 0, tracks: [], position: 88, duration: 100, playing: false, error: "",
      play: noop, seek: noop, select: noop,
      cache: { active: [{ start: 85, end: 95 }], ready: [{ start: 80, end: 85 }] },
    },
  }));
  expect(markup.match(/class="track-cache-line"/g)).toHaveLength(1);
  expect(markup).toContain('track-cache-segment active" title="正在缓存 01:25.000–01:35.000" style="left:85%;width:10%"');
  expect(markup).toContain('track-cache-segment ready" title="已缓存 01:20.000–01:25.000" style="left:80%;width:5%"');
});
