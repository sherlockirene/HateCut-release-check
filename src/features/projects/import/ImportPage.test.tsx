import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import ImportPage from "./ImportPage";

test("项目创建和项目内导入共用素材入口，产品中无私人样稿", () => {
  const setup = renderToStaticMarkup(<ImportPage onSubmit={async () => {}} />);
  expect(setup).toContain("新建项目");
  expect(setup).toContain("项目名称");
  expect(setup).toContain("自动创建同名文件夹");
  expect(setup).toContain("选择素材");
  expect(setup).not.toContain("样稿");
  const ingest = renderToStaticMarkup(<ImportPage append onSubmit={async () => {}} />);
  expect(ingest).toContain("导入素材");
  expect(ingest).not.toContain("项目名称");
  expect(ingest).not.toContain("自动创建同名文件夹");
});

test("桌面新建是首页上的可取消表单，空状态没有主序列开关", () => {
  const setup = renderToStaticMarkup(<ImportPage onBack={() => {}} onSubmit={async () => {}} />);
  expect(setup).toMatch(/<dialog[^>]*aria-label="新建项目"/);
  for (const label of ["项目名称", "拖入音频或视频", "稍后添加", "选择素材…", "取消", "创建项目…"]) {
    expect(setup).toContain(label);
  }
  expect(setup).toMatch(/<button[^>]*type="submit"[^>]*disabled/);
  for (const other of ["加入主序列", "titlebar", "从项目导入", "导入素材"]) expect(setup).not.toContain(other);
});

test("浏览器录音入口与项目内追加素材不复用新建弹窗", () => {
  const browser = renderToStaticMarkup(<ImportPage onImport={() => {}} />);
  expect(browser).toContain('aria-label="选择音频"');
  expect(browser).toContain('class="titlebar"');
  const append = renderToStaticMarkup(<ImportPage append onSubmit={async () => {}} onImportProject={async () => {}} />);
  expect(append).toContain("从项目导入…");
  expect(append).toContain('aria-label="关闭导入"');
  for (const view of [browser, append]) {
    expect(view).not.toContain("<dialog");
    expect(view).not.toContain("项目名称");
  }
});

test("桌面新建用独立的模式开关，默认按需，空项目也能选保留全部", () => {
  const home = renderToStaticMarkup(<ImportPage onSubmit={async () => {}} />);
  const toggle = home.match(/<button[^>]*role="switch"[^>]*>[\s\S]*?<\/button>/)?.[0];
  expect(toggle).toContain('type="button"');
  expect(toggle).toContain('aria-checked="false"');
  expect(toggle).toContain('aria-label="保留全部播放缓存"');
  expect(toggle).toContain("按需缓存");
  expect(toggle).toContain("保留全部");
  expect(home).not.toContain('type="checkbox"');
  expect(home.match(/class="new-project-cache-row"/g)).toHaveLength(1);
  expect(home).not.toContain("添加素材后估算");
  expect(home).not.toContain('class="new-project-cache-estimate"');
  expect(home).toContain('aria-label="按需缓存上限"');
  expect(home).toMatch(/<option value="2048" selected="">2 GiB/);
  expect(home).toContain("512 MiB");
  expect(home).toContain("16 GiB");
  expect(home).toContain("更省磁盘");
  expect(home).toContain("偶尔跳听");
  expect(home).toContain("重新准备");
  expect(home).toContain("不是项目总占用");
  expect(home).not.toContain("反复精剪");
  expect(home).toContain("aria-describedby");
  expect(home).not.toContain('checked=""');
  expect(renderToStaticMarkup(<ImportPage append onSubmit={async () => {}} />)).not.toContain('role="switch"');
});

test("播放缓存按容器时长和所有真实流估算，未知时长不是 0", async () => {
  const { cacheEstimate } = await import("./ImportPage");
  const tracks = [0, 1, 2].map(streamIndex => ({ streamIndex, title: null, durationUs: 0, startUs: null }));
  const media = { tracks, primaryStreamIndex: 0, startUs: 0, durationUs: 302881000 };
  expect(cacheEstimate([])).toBe("添加素材后估算");
  expect(cacheEstimate([{ media }])).toBe("约 116–349 MB");
  const long = { ...media, durationUs: 17934000000 };
  const one = { ...long, tracks: [tracks[1]], primaryStreamIndex: 1 };
  expect(cacheEstimate([{ media: long }])).toBe("约 6.9–20.7 GB");
  expect(cacheEstimate([{ media: one }])).toBe("约 6.9 GB");
  expect(cacheEstimate([{ media: one }, { media: long }])).toBe("约 13.8–27.5 GB");
  expect(cacheEstimate([{ input: "a", media: long }, { input: "a", media: long }])).toBe("约 6.9–20.7 GB");
  expect(cacheEstimate([{ media: { ...long, tracks: [...tracks, tracks[2]] } }])).toBe("约 6.9–20.7 GB");
  expect(cacheEstimate([{ media: { ...media, durationUs: 3600000000 } }])).toBe("约 1.4–4.1 GB");
  expect(cacheEstimate([{ media: { ...media, durationUs: null } }])).toContain("未知");
});
