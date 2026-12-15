import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import App from "./App";

test("合成素材提供选区工具、前后试听和固定标记筛选，波形默认折叠", () => {
  const clip = { id: "example", start: 0, end: 2, text: "人工合成的测试句。", group: 0 };
  const page = renderToStaticMarkup(<App demo={{
    source: { start: 0, end: 2 }, groups: [{ id: 0, start: 0, label: "测试" }],
    order: [clip.id], firstEdit: { order: [clip.id], deleted: [] },
    clipMap: new Map([[clip.id, clip]]), paragraphs: new Map([[clip.id, clip.id]]),
  }} />);

  for (const text of ["剪辑工具栏", "文稿大纲", "剪切", "复制", "粘贴", "加标记",
    "试听原版", "试听剪后", "导出 WAV", "精修口语", "处理重复", "<article"]) {
    expect(page).toContain(text);
  }
  expect(page).not.toContain('aria-label="定位到音频时间"');
  expect(page).not.toContain('aria-label="编辑粒度"');
  const marks = page.match(/<section[^>]+aria-label="标记筛选">([\s\S]*?)<\/section>/)?.[1];
  expect(marks).not.toContain("<h2>标记</h2>");
  expect(marks).toMatch(/<div[^>]+aria-label="标记筛选条件">[\s\S]*aria-label="用途"[\s\S]*aria-label="来源"[\s\S]*<\/div>/);
  const outline = page.match(/<nav aria-label="文稿大纲">([\s\S]*?)<\/nav>/)?.[1];
  expect(outline).toContain("测试");
  expect(outline).not.toContain("<time");
});

test("三级大纲只展示标题，折叠控件与定位按钮分别可聚焦", () => {
  const groups = [
    { id: 0, start: 0, label: "从煤城出发", level: 1 },
    { id: 1, start: 2, label: "煤城童年的感官记忆", level: 2 },
    { id: 2, start: 4, label: "炉火和街道", level: 3 },
  ] as const;
  const clips = groups.map(({ id, start }) => ({ id: `clip-${id}`, start, end: start + 2, text: "测试句", group: id }));
  const order = clips.map(({ id }) => id);
  const page = renderToStaticMarkup(<App demo={{
    source: { start: 0, end: 6 }, groups: [...groups], order, firstEdit: { order, deleted: [] },
    clipMap: new Map(clips.map((clip) => [clip.id, clip])), paragraphs: new Map(order.map((id) => [id, id])),
  }} sourceTrack={{
    name: "访谈", tracks: [], track: 0, position: 0, duration: 6,
    playing: false, error: "", play() {}, seek() {}, select() {},
  }} initialSelection={[order[1]]} />);

  const outline = page.match(/<nav aria-label="文稿大纲">([\s\S]*?)<\/nav>/)?.[1];
  expect(outline).toContain('aria-expanded="true"');
  expect(outline).toContain('aria-current="location"');
  expect(outline).not.toMatch(/<time|>H[123]</);
  for (const { level, label } of groups) {
    expect(outline).toContain(`data-level="${level}"`);
    expect(outline).toMatch(new RegExp(`<button[^>]*>${label}</button>`));
  }
});
