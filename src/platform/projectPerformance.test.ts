import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { createDesktopProject } from "./nativeProjects";
import { ProjectPerformance } from "./projectPerformance";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), isTauri: () => true }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
const values = new Map<string, string>();
beforeEach(() => {
  vi.resetAllMocks();
  values.clear();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
    removeItem: (key: string) => values.delete(key),
  });
});
afterEach(() => { vi.unstubAllGlobals(); });

test("首次默认关闭，确认开启后每个项目都在统计就绪后挂载和恢复队列", async () => {
  const ipc = vi.mocked(invoke);
  const update = vi.fn();
  const session = new ProjectPerformance(update);
  const mount = vi.fn();
  await session.enter("ordinary", mount);
  expect(ipc).not.toHaveBeenCalled();
  mount.mockClear();
  session.arm(true);
  let ready!: () => void;
  ipc.mockImplementationOnce(() => new Promise<void>(resolve => { ready = resolve; }));
  const handoff = session.enter("existing", mount);
  await vi.waitFor(() => expect(ipc).toHaveBeenCalledWith("speech_performance", { path: "existing", action: "start" }));
  expect(mount).not.toHaveBeenCalled();
  await expect(session.enter("racing", mount)).rejects.toThrow();
  ready();
  await handoff;
  expect(mount).toHaveBeenCalledTimes(1);
  expect(update).toHaveBeenLastCalledWith(true);
  await session.leave();
  expect(ipc).toHaveBeenLastCalledWith("speech_performance", { path: "existing", action: "stop" });
  await session.enter("other", mount);
  expect(ipc).toHaveBeenCalledTimes(3);
  expect(ipc).toHaveBeenLastCalledWith("speech_performance", { path: "other", action: "start" });
});

test.each([{ items: [] }, { items: [{ input: "audio.wav" }] }])("空白和带素材的新建仅对保存成功的最终路径采集：%j", async ({ items }) => {
  const update = vi.fn();
  new ProjectPerformance(update).arm(true);
  const session = new ProjectPerformance(update);
  const mount = vi.fn();
  const create = async () => {
    const path = await createDesktopProject("节目", items, true);
    if (path) await session.enter(path, mount);
  };
  vi.mocked(open).mockResolvedValueOnce(null);
  await create();
  expect(invoke).not.toHaveBeenCalled();
  vi.mocked(open).mockResolvedValue("/临时");
  vi.mocked(invoke).mockRejectedValueOnce(new Error("同名目录"));
  await expect(create()).rejects.toThrow("同名目录");
  expect(update).toHaveBeenLastCalledWith(true);
  expect(mount).not.toHaveBeenCalled();
  vi.mocked(invoke).mockResolvedValueOnce("/临时/节目/节目.podedit");
  await create();
  expect(invoke).toHaveBeenLastCalledWith("speech_performance", { path: "/临时/节目/节目.podedit", action: "start" });
  expect(mount).toHaveBeenCalledOnce();
  expect(Math.max(...vi.mocked(invoke).mock.invocationCallOrder)).toBeLessThan(mount.mock.invocationCallOrder[0]);
  expect(update).toHaveBeenLastCalledWith(true);
});

test("取消勾选不启动；启动失败不消耗开关，也不挂载半启用的编辑器", async () => {
  const update = vi.fn();
  const session = new ProjectPerformance(update);
  const mount = vi.fn();
  session.arm(true);
  session.arm(false);
  await session.enter("off", () => {});
  expect(invoke).not.toHaveBeenCalled();
  session.arm(true);
  vi.mocked(invoke).mockRejectedValueOnce(new Error("统计不可用"));
  await expect(session.enter("a", mount)).rejects.toThrow("统计不可用");
  expect(mount).not.toHaveBeenCalled();
  expect(update).toHaveBeenLastCalledWith(true);
  await session.enter("b", mount);
  expect(invoke).toHaveBeenLastCalledWith("speech_performance", { path: "b", action: "start" });
});

test("重挂载记住开启与关闭，项目切换不消费开关或保存工程内容", async () => {
  const update = vi.fn();
  new ProjectPerformance(update).arm(true);
  const restored = new ProjectPerformance(update);
  await restored.enter("first-private", () => {});
  await restored.enter("second-private", () => {});
  await restored.leave();
  expect(vi.mocked(invoke).mock.calls.map(([, payload]) => payload)).toEqual([
    { path: "first-private", action: "start" },
    { path: "first-private", action: "stop" },
    { path: "second-private", action: "start" },
    { path: "second-private", action: "stop" },
  ]);
  expect([...values.values()]).toEqual(["1"]);
  restored.arm(false);
  await new ProjectPerformance(update).enter("after-relaunch", () => {});
  expect(invoke).toHaveBeenCalledTimes(4);
  expect(update).toHaveBeenLastCalledWith(false);
});

test("无效或无法访问的本地存储默认关闭，当前会话仍能切换", async () => {
  const update = vi.fn();
  new ProjectPerformance(update).arm(true);
  const [key] = values.keys();
  values.set(key, "true");
  await new ProjectPerformance(update).enter("bad", () => {});
  vi.stubGlobal("localStorage", {
    getItem: () => { throw new Error("blocked"); },
    setItem: () => { throw new Error("blocked"); },
  });
  const current = new ProjectPerformance(update);
  await current.enter("private", () => {});
  expect(invoke).not.toHaveBeenCalled();
  current.arm(true);
  await current.enter("enabled", () => {});
  expect(invoke).toHaveBeenCalledWith("speech_performance", { path: "enabled", action: "start" });
});

test("桌面首页首次渲染即显示上次开关，未开工程不采集", async () => {
  const { createElement } = await import("react");
  const { renderToStaticMarkup } = await import("react-dom/server");
  const { default: AppShell } = await import("../app/AppShell");
  const toggle = () => {
    const html = renderToStaticMarkup(createElement(AppShell));
    const input = html.match(/打开或新建项目时采集性能\s*(<input[^>]+>)/)?.[1];
    expect(input).toContain('role="switch"');
    return input;
  };
  expect(toggle()).not.toContain("checked");
  const session = new ProjectPerformance(vi.fn());
  session.arm(true);
  expect(toggle()).toContain("checked");
  session.arm(false);
  expect(toggle()).not.toContain("checked");
  expect(invoke).not.toHaveBeenCalled();
});
