import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import App from "../features/editor/App";
import ProjectHome from "../features/projects/ProjectHome";
import { projectTrack, type MediaAsset } from "../shared/multitrack";

const asset: MediaAsset = {
  id: "asset-1", path: "/素材/下集.mkv", alignmentStatus: "partial", alignedStreams: [0],
  media: { startUs: 700_000, durationUs: 1_000_000, primaryStreamIndex: 0, tracks: [
    { streamIndex: 0, title: "合并", startUs: 700_000, durationUs: null },
    { streamIndex: 2, title: "嘉宾", startUs: 900_000, durationUs: 500_000 },
  ] },
};

test("多轨复用原文稿编辑器和现有播放器，首页保留单入口", () => {
  const html = renderToStaticMarkup(<App demo={projectTrack(asset).workspace} sourceTrack={{
    name: "下集", track: 0, tracks: asset.media.tracks, position: 0.2, duration: 1,
    playing: false, error: "", play() {}, seek() {}, select() {},
  }} />);
  for (const label of ["document-page", "transport-strip", "文稿大纲", "音轨时间线", "合并", "嘉宾"]) expect(html).toContain(label);
  expect(html).not.toContain("multi-workspace");
  const home = renderToStaticMarkup(<ProjectHome projects={[]} onOpen={async () => {}} onManage={async () => {}} onImport={() => {}} />);
  expect(home.match(/<button\b/g)).toHaveLength(1);
});

test("保留源文字和标记，并将容器时间投影到共同播放位置", () => {
  const { workspace, marks } = projectTrack(asset, {
    words: [{ id: "source~id", text: "下集", startUs: 900_000, endUs: 940_000 }],
    marks: [{ id: "mark", type: "filler", anchor: { ids: ["source~id"] }, note: "一句" }],
    outline: [{ id: "intro", label: "开场", firstWordId: "source~id", lastWordId: "source~id" }],
  });
  const word = workspace.clipMap.get(marks[0].anchor.ids[0]);
  expect(word?.start).toBe(0.2);
  expect(word?.text).toBe("下集");
  expect(workspace.groups[word!.group].label).toBe("开场");
});

test("桌面首页提供存储与卸载入口", () => {
  const html = renderToStaticMarkup(<ProjectHome projects={[]} onConnectCodex={async () => ""}
    onOpen={async () => {}} onManage={async () => {}} onImport={() => {}} />);
  expect(html).toContain("存储与卸载");
});
