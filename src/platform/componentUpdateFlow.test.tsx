import { act, type ReactNode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import ComponentManager from "../features/components/ComponentManager";
import UpdateDialog from "../features/updates/UpdateDialog";
import { mountPanelFixture } from "./nativePanelFixture";

const fixture = vi.hoisted(() => ({
  invoke: vi.fn(), choose: vi.fn(), overlay: undefined as { open: boolean; onOpenChange(value: boolean): void } | undefined,
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: fixture.invoke, Channel: class { onmessage?: (value: number) => void; },
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: fixture.choose }));
vi.mock("@radix-ui/react-alert-dialog", () => ({
  Root: (props: { open: boolean; onOpenChange(value: boolean): void; children: ReactNode }) => {
    fixture.overlay = props;
    return props.open ? props.children : null;
  },
  Portal: ({ children }: { children: ReactNode }) => children,
  Overlay: () => null,
  Content: ({ children }: { children: ReactNode }) => <section>{children}</section>,
  Title: ({ children }: { children: ReactNode }) => <h2>{children}</h2>,
  Description: ({ children }: { children: ReactNode }) => <p>{children}</p>,
  Cancel: ({ children }: { children: ReactNode }) => <button onClick={() => fixture.overlay?.onOpenChange(false)}>{children}</button>,
}));

let panel: ReturnType<typeof mountPanelFixture>;
const requests = () => fixture.invoke.mock.calls;
function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { resolve, reject, promise };
}
const press = (text: string) => act(async () => panel.click(text));
beforeEach(() => {
  fixture.invoke.mockReset();
  fixture.choose.mockReset();
  fixture.overlay = undefined;
  panel = mountPanelFixture();
});
afterEach(async () => { await panel.unmount(); vi.unstubAllGlobals(); });

it("组件目录取消不探测；切换失败回读旧后端，不发出已切换通知", async () => {
  const installed = { models: [{ id: "runtime", installed: true, version: "1", bytes: 10 }], source: "", override: false };
  const profile = { id: "automatic-profile", name: "合成原生", version: "1", worker: "CPU", managed: true, punctuation: true };
  fixture.invoke.mockImplementation(async (command, { op }) => {
    expect(command).toBe("component_action");
    if (op === "select") throw new Error("测试后端不可用");
    if (op === "profiles") return { profiles: [profile], current: profile.id, python: { available: true } };
    return installed;
  });
  await panel.render(<ComponentManager />);
  const changed = vi.fn();
  window.addEventListener("podcast-components-changed", changed);
  await press("模型与组件");
  expect(requests().map(([, args]) => args)).toEqual([
    { op: "list", id: "", input: null }, { op: "profiles", id: "", input: null }, { op: "catalog", id: "", input: null },
  ]);
  fixture.choose.mockResolvedValueOnce(null);
  await press("选择目录");
  expect(requests()).toHaveLength(3);
  fixture.choose.mockResolvedValueOnce("/synthetic/verified-catalog");
  await press("选择目录");
  expect(fixture.choose).toHaveBeenCalledWith({ directory: true, multiple: false, title: "选择已签名的组件目录" });
  expect(requests().slice(-1)[0][1]).toEqual({ op: "catalog", id: "", input: "/synthetic/verified-catalog" });
  const select = panel.query(node => node.tagName === "SELECT");
  await act(async () => { select.value = "python"; panel.dispatch(select, "change"); });
  expect(requests().slice(-2).map(([, args]) => args)).toEqual([
    { op: "select", id: "python", input: null }, { op: "profiles", id: "", input: null },
  ]);
  expect(panel.element.allText).toContain("测试后端不可用");
  expect(panel.element.allText).not.toContain("已切换");
  expect(changed).not.toHaveBeenCalled();
});

it("已安装组件先确认；签名检查失败不显示更新成功或惊动处理队列", async () => {
  const plan = { version: "2", download: 12, bytes: 12, required: 12, urls: ["/synthetic/v2"] };
  const ready = vi.fn();
  fixture.invoke.mockImplementation(async (command, { op, id }) => {
    expect(command).toBe("component_action");
    if (op === "update") {
      expect(id).toBe("runtime");
      throw { code: "COMPONENT_SIGNATURE", message: "测试签名失败" };
    }
    return { models: [{ id: "runtime", installed: true, version: "1", bytes: 10, available: plan }], source: "/synthetic/verified-catalog", override: false };
  });
  await panel.render(<ComponentManager onReady={ready} />);
  await press("安装语音组件");
  const changed = vi.fn();
  window.addEventListener("podcast-components-changed", changed);
  await press("更新");
  expect(requests().some(([, args]) => args.op === "update")).toBe(false);
  await press("更新");
  expect(requests().slice(-1)[0][1]).toEqual({ op: "update", id: "runtime", input: "/synthetic/verified-catalog" });
  expect(panel.element.allText).toContain("测试签名失败");
  expect(panel.element.allText).toContain("已安装 · 1");
  expect(changed).not.toHaveBeenCalled();
  expect(ready).not.toHaveBeenCalled();
});

it("更新校验失败可重试，下载跨首页重挂载，验证成功才允许安装指定版本", async () => {
  const info = { current: "0.1.0", version: "0.1.1", available: true, changes: ["虚构更新"], automatic: false };
  const first = deferred<void>(), second = deferred<void>();
  let downloads = 0;
  fixture.invoke.mockImplementation(async (command) => {
    if (command === "update_check") return info;
    if (command === "update_download") return ++downloads === 1 ? first.promise : second.promise;
    if (command === "update_install") throw new Error("合成安装错误");
    throw new Error("unexpected " + command);
  });
  await panel.render(<UpdateDialog disabled={false} />);
  await press("检查更新");
  expect(panel.element.allText).toContain("发现新版本");
  await press("下载更新");
  const progress = () => requests().filter(([name]) => name === "update_download").slice(-1)[0][1].progress;
  await act(async () => progress().onmessage(36));
  expect(panel.element.allText).toContain("36%");
  expect(requests().some(([cmd]) => cmd === "update_install")).toBe(false);
  await act(async () => { first.reject(new Error("测试签名验证失败")); });
  expect(panel.element.allText).toContain("测试签名验证失败");
  await press("重试");
  await press("下载更新");
  await panel.render(null);
  await act(async () => progress().onmessage(71));
  await panel.render(<UpdateDialog disabled={false} />);
  await press("查看下载进度");
  expect(panel.element.allText).toContain("71%");
  await act(async () => second.resolve());
  expect(panel.element.allText).toContain("签名验证通过");
  await press("安装并重新启动");
  expect(requests().slice(-1)[0]).toEqual(["update_install", { version: info.version }]);
  expect(panel.element.allText).toContain("合成安装错误");
  expect(requests().filter(([name]) => name === "update_download").map(([, args]) => args.version)).toEqual([info.version, info.version]);
});
