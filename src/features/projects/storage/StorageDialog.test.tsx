import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import type { StoragePlan } from "../../../platform/nativeStorage";
import StorageDialog from "./StorageDialog";
import { StoragePlanView } from "./StoragePlanView";

const items: StoragePlan["items"] = [
  { id: "downloads", name: "未完成下载", note: "下次从头下载", group: "clear", bytes: 1024, paths: ["/demo/download"] },
  { id: "project:1", name: "演示工程", note: "重新生成", group: "clear", bytes: 2048, paths: ["/demo/cache"] },
  { id: "vad", name: "语音检测", note: "改用音量判断", group: "optional", bytes: 4096, paths: ["/demo/vad"] },
  { id: "agent", name: "Codex 技能", note: "保留集成", group: "locked", bytes: 8192, paths: ["/demo/skill"] },
];
function view(action: "inspect" | "clean" | "reset" | "uninstall", entries = items, selected: string[] = []) {
  const plan = { bytes: entries.reduce((sum, item) => sum + item.bytes, 0), projectBytes: 2048, items: entries };
  const noop = () => {};
  return renderToStaticMarkup(<StoragePlanView action={action} plan={plan} selected={selected}
    onToggle={noop} onPreview={noop} onConfirm={noop} onClose={noop} />);
}

test("存储入口保留原生模态和禁用保护", () => {
  const page = renderToStaticMarkup(<StorageDialog disabled />);
  expect(page).toContain("存储与卸载");
  expect(page).toContain("<dialog");
  expect(page).toMatch(/<button[^>]*disabled/);
});

test("总量分开，分组说明影响，技能只读，初始没有选择，不能一键清空模型", () => {
  const page = view("inspect");
  for (const text of ["应用数据", "已知项目缓存", "可清理", "影响部分功能", "只展示", "改用音量判断", "Codex 技能", "/demo/skill"]) expect(page).toContain(text);
  expect(page.match(/type="checkbox"/g)).toHaveLength(3);
  expect(page).not.toContain("checked");
  expect(page).not.toContain("清理模型与组件");
  expect(page).toMatch(/<button[^>]*disabled[^>]*>查看清理清单/);
});

test("仅统计可选项，不将未知 ID、只读行或重复勾选计入估算", () => {
  const page = view("inspect", items, ["agent", "downloads", "downloads", "?", "vad"]);
  expect(page).toContain("已选 2 项");
  expect(page).toContain("5 KiB");
  expect(page).not.toMatch(/<button[^>]*disabled[^>]*>查看清理清单/);
});

test("清理预览只含所选项和后果，空清单不能执行", () => {
  const page = view("clean", [items[2]]);
  for (const t of ["语音检测", "改用音量判断", "4 KiB", "确认清理", "取消"]) expect(page).toContain(t);
  expect(page).not.toMatch(/Codex 技能|退出并卸载|未完成下载/);
  expect(view("clean", [])).toMatch(/<button[^>]*disabled[^>]*>确认清理/);
});

test("重置与卸载明确永久影响并保留 Codex", () => {
  for (const op of ["reset", "uninstall"] as const) {
    const page = view(op, [items[0]]);
    for (const t of ["先备份", "内部工程", "媒体副本", "保留 Codex 技能和集成"]) expect(page).toContain(t);
    expect(page).toContain(op === "reset" ? "保留应用程序" : "当前应用也会被删除");
  }
});
