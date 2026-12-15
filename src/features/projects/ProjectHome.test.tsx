import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import ProjectHome from "./ProjectHome";
import App from "../editor/App";

test("首页展示历史项目与管理入口，删除须明确确认", () => {
  const html = renderToStaticMarkup(<ProjectHome projects={[{ id: "a", name: "访谈 A", updated: 0, cacheBytes: 1536 }]}
    onImport={() => {}} onPick={async () => {}} onOpen={async () => {}} onManage={async () => {}} />);
  expect(html).toContain("访谈 A");
  expect(html).toContain("新建项目");
  expect(html).toContain("打开项目");
  expect(html).toContain("1.5 KB");
  expect(html).not.toContain("清空缓存");
  expect(html).not.toContain("删除项目文件");
  expect(html).not.toContain("复制启动记录");
  expect(html).not.toContain("确认删除");
  expect(renderToStaticMarkup(<App onHome={() => {}} />)).toContain("返回首页");
});

test("首页将项目操作放在工具栏，项目列表保留日期和缓存", () => {
  const html = renderToStaticMarkup(<ProjectHome projects={[{ id: "a", name: "街区访谈", updated: 1797033600000, cacheBytes: 1536 }]}
    onImport={() => {}} onPick={async () => {}} onConnectCodex={async () => ""} onOpen={async () => {}} onManage={async () => {}} />);
  const toolbar = html.match(/<header[^>]*>([\s\S]*?)<\/header>/)?.[1];
  expect(toolbar).toContain("新建项目");
  expect(toolbar).toContain("打开项目");
  expect(toolbar).toContain("连接 Codex");
  expect(toolbar).toContain("模型与组件");
  expect(html).toMatch(/最近项目<\/h1>.*?更多<\/button>.*?popover="auto".*?诊断.*?复制启动记录<\/button>/);
  expect(html).not.toContain("打开或新建项目时采集性能");
  expect(html).toMatch(/<ul[^>]*aria-label="最近项目列表"/);
  expect(html).toMatch(/<time[^>]*dateTime="[^"]+"[^>]*>[^<]+<\/time>/);
  expect(html).toContain('aria-label="街区访谈 的缓存 1.5 KB"');
});

test("有内置示例时才展示主动体验入口，打开新建项目时停用", () => {
  const props = { projects: [], onImport: () => {}, onOpen: async () => {}, onManage: async () => {} };
  const example = async () => { throw new Error("不能在渲染首页时打开示例"); };
  expect(renderToStaticMarkup(<ProjectHome {...props} />)).not.toContain("体验示例");
  expect(renderToStaticMarkup(<ProjectHome {...props} onTryExample={example} />)).toContain("体验示例");
  expect(renderToStaticMarkup(<ProjectHome {...props} onTryExample={example} creating />))
    .toMatch(/<button[^>]*disabled[^>]*打开一份可自由剪辑和导出的虚构访谈/);
});

test("整目录确认明确说明路径与文件范围，共享目录不误报", async () => {
  const { deletePrompt } = await import("./ProjectHome");
  const target = "/合成/访谈 A";
  const folder = deletePrompt("访谈 A", { directory: true, target, token: "a" });
  expect(folder.description).toContain(target);
  expect(folder.description).toContain("原始录音");
  expect(folder.description).toContain("导出");
  expect(folder.description).toContain("文件夹外");
  expect(folder.label).toContain("废纸篓");
  const file = deletePrompt("访谈 A", { directory: false, target: target + "/访谈 A.podedit", token: "b" });
  expect(file.description).toContain("访谈 A.podedit");
  expect(file.description).toContain("保留所在文件夹");
  expect(deletePrompt("本地", undefined).description).not.toContain("废纸篓");
});

test("原生项目只用同一删除确认说明如何停止后台任务，浏览器项目不误报", async () => {
  const { deletePrompt } = await import("./ProjectHome");
  for (const directory of [false, true]) {
    const prompt = deletePrompt("合成项目", { directory, target: "/合成目录", token: "test" });
    expect(prompt.description).toContain("先停止本项目的后台音频处理");
    expect(prompt.description).toContain("废纸篓");
  }
  expect(deletePrompt("浏览器项目").description).not.toContain("后台音频处理");
});
