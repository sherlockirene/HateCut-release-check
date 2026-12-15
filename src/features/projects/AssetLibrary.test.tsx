import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import { AssetLibrary } from "./AssetLibrary";

test("成片模式下源轨可预听，手动对齐时保留整轨继续入口", () => {
  const html = renderToStaticMarkup(<AssetLibrary sequenceOnly currentPosition={0} onDrag={() => {}}
    sourceLibrary={{ busy: false, choose() {}, add() {}, speechControl() {},
      assets: [{ id: "a", path: "/录音.wav", alignmentStatus: "pending", alignedStreams: [],
        media: { startUs: 0, durationUs: 4000000, primaryStreamIndex: 0,
          tracks: [{ streamIndex: 0, title: "嘉宾", startUs: 0, durationUs: 4000000 }] } }],
      speechJobs: [{ assetId: "a", stream: 0, paused: true, running: 1, manualRunning: 1,
        queued: 2, cancelled: 0, failed: 0, review: 0, done: 0 }] }} />);
  expect(html).toContain("预听 嘉宾");
  expect(html).toContain("已暂停");
  expect(html).toMatch(/aria-label="继续 嘉宾 的语音处理"[^>]*title="继续处理">/);
  expect(html).toMatch(/<button disabled="">[\s\S]*插入到播放头/);
});
