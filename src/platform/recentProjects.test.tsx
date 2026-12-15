import { act, StrictMode, type ComponentProps } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { TestElement } from "./nativePanelFixture";
import AppShell from "../app/AppShell";
import type ProjectHome from "../features/projects/ProjectHome";
import type ImportPage from "../features/projects/import/ImportPage";
import type { ProjectEntry } from "./projects";

type HomeProps = ComponentProps<typeof ProjectHome>;
type Demo = { home?: (path?: string) => string };
const state = vi.hoisted(() => ({
  ipc: vi.fn(),
  listen: vi.fn(),
  choose: vi.fn(),
  listenDrop: vi.fn(),
  unlistenDrop: vi.fn(),
  save: vi.fn(),
  importSheet: undefined as ComponentProps<typeof ImportPage> | undefined,
  unlisten: vi.fn(),
  listProjects: vi.fn<() => Promise<ProjectEntry[]>>(),
  recentLoaded: vi.fn(),
  sizesLoaded: vi.fn(),
  connectDemo: vi.fn(),
  disconnectDemo: vi.fn(),
  leaveDemo: vi.fn(),
  desktop: true,
  home: undefined as HomeProps | undefined,
  receiveOpen: undefined as (() => void) | undefined,
  demo: undefined as Demo | undefined,
  editor: undefined as { path: string; onHome(): void } | undefined,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: state.ipc, isTauri: () => state.desktop }));
vi.mock("@tauri-apps/api/event", () => ({ listen: state.listen }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: state.listenDrop }) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: state.choose, save: state.save }));
vi.mock("./projects", async original => ({
  ...await original<typeof import("./projects")>(), listProjects: state.listProjects,
}));
vi.mock("./startup", () => ({
  recentLoaded: state.recentLoaded, sizesLoaded: state.sizesLoaded, homeCommitted: vi.fn(), copyStartup: vi.fn(),
}));
vi.mock("./editorWindow", () => ({ expandEditorWindow: vi.fn(), restoreHomeWindow: vi.fn() }));
vi.mock("./projectPerformance", () => ({ performanceAvailable: false }));
vi.mock("./liveDemo", () => ({
  LiveDemo: class {
    home?: Demo["home"];
    constructor() { state.demo = this; }
    connect() { state.connectDemo(); return state.disconnectDemo; }
    leave() { state.leaveDemo(); }
  },
}));
vi.mock("../features/editor/App", () => ({ default: () => null }));
vi.mock("../features/editor/SharedSourceEditor", () => ({
  default: (props: NonNullable<typeof state.editor>) => { state.editor = props; return null; },
}));
vi.mock("../features/projects/import/ImportPage", () => ({
  default: (props: ComponentProps<typeof ImportPage>) => { state.importSheet = props; return null; },
  useDroppedPaths: vi.fn(),
}));
vi.mock("../features/projects/ProjectHome", async original => ({
  ...await original<typeof import("../features/projects/ProjectHome")>(),
  default: (props: HomeProps) => { state.home = props; return null; },
}));
vi.mock("../features/projects/storage/StorageDialog", () => ({ default: () => null }));
vi.mock("../features/updates/UpdateDialog", () => ({ default: () => null }));
vi.mock("../features/components/ComponentManager", () => ({ default: () => null }));
vi.mock("../shared/theme/AppearanceControl", () => ({ AppearanceControl: () => null }));
vi.mock("../shared/confirmation/ConfirmationDialog", () => ({ default: () => null }));

const recentKey = "podcast-source-projects";
const fileA = "/fixture/a.podedit", fileB = "/fixture/b.podedit";
const linked = (path: string, name: string, updated = 10): ProjectEntry => ({
  id: "source-project:" + path, name, updated, linked: true,
});
const local = (name: string, updated = 20, id = name): ProjectEntry => ({ id, name, updated });
const info = (title: string | null, cacheBytes: number, storageId: string | null = "synthetic-storage") => ({
  title, cacheBytes, cacheAvailable: true, retainPlayback: false, storageId, missingMedia: [],
});
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
function currentHome() {
  if (!state.home) throw new Error("Expected mounted project homepage");
  return state.home;
}
let root: Root | undefined;
let storage: Map<string, string>;
let replies: { openProject(path: string): unknown; projectFiles(path: string): unknown; pendingOpen(): unknown;
  relink(): unknown; create(): unknown; manage(name: string): unknown; probe(): unknown; connect(): unknown };
let host: TestElement;

function click(label: string) {
  const button = host.find(node => node.tagName === "BUTTON" && node.allText === label);
  if (!button) throw new Error("Missing dialog button: " + label);
  const event = new Event("click", { bubbles: true, cancelable: true });
  Object.defineProperty(event, "target", { value: button });
  host.dispatchEvent(event);
}
let eventLog: string[];
let installing: boolean;

beforeEach(() => {
  vi.resetAllMocks();
  state.desktop = true;
  state.home = state.demo = state.editor = state.receiveOpen = state.importSheet = undefined;
  storage = new Map();
  installing = false;
  eventLog = [];
  replies = { openProject: () => undefined, projectFiles: () => info(null, 0), pendingOpen: () => null,
    relink: () => 0, create: () => fileB, manage: () => undefined, probe: () => undefined, connect: () => ({ connected: false }) };
  state.listProjects.mockResolvedValue([]);
  state.listenDrop.mockResolvedValue(state.unlistenDrop);
  state.recentLoaded.mockImplementation(() => eventLog.push("recent"));
  state.sizesLoaded.mockImplementation(() => eventLog.push("sizes"));
  state.listen.mockImplementation(async (name, receive) => {
    if (name !== "open-project-file") throw new Error("Unexpected listener " + name);
    state.receiveOpen = receive;
    return state.unlisten;
  });
  state.ipc.mockImplementation(async (name: string, args?: { path: string }) => {
    if (name === "active_project") return;
    if (name === "multitrack_open" && args) return replies.openProject(args.path);
    if (name === "project_take_open") return replies.pendingOpen();
    if (name === "wave_clear_cache") return 1024;
    if (name === "project_relink") return replies.relink();
    if (name === "project_probe") return replies.probe();
    if (name === "connect_codex") return replies.connect();
    if (name === "project_create_in") return replies.create();
    if (["project_rename", "project_delete", "project_reveal", "project_save_as", "project_package"].includes(name)) return replies.manage(name);
    if (name === "project_files" && args) {
      eventLog.push(args.path);
      return replies.projectFiles(args.path);
    }
    throw new Error("Unexpected Tauri request: " + name);
  });
  const targetWindow = Object.assign(new EventTarget(), { HTMLIFrameElement: class {}, scrollTo: vi.fn() });
  // Run the real AppShell effects and callbacks. Platform children are fakes,
  // and the real Home renders its markup separately (no OS/browser IO).
  const ownerDocument = Object.assign(new EventTarget(), {
    nodeType: 9, defaultView: targetWindow,
    querySelector: (selector: string) => installing && selector === '[data-update-stage="installing"]' ? {} : null,
  });
  Object.assign(ownerDocument, { createElement: (tag: string) => new TestElement(ownerDocument, tag),
    createElementNS: (namespaceURI: string, tag: string) => Object.assign(new TestElement(ownerDocument, tag), { namespaceURI }),
    createTextNode: (value: string) => Object.assign(new TestElement(ownerDocument, "#text"), { nodeType: 3, textContent: value }) });
  host = new TestElement(ownerDocument, "div");
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("window", targetWindow);
  vi.stubGlobal("document", ownerDocument);
  vi.stubGlobal("HTMLIFrameElement", targetWindow.HTMLIFrameElement);
  vi.stubGlobal("Element", TestElement);
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value),
  });
  root = createRoot(host as unknown as HTMLElement);
});

async function unmount() {
  if (!root) return;
  const mounted = root;
  root = undefined;
  await act(async () => mounted.unmount());
}
afterEach(async () => {
  await unmount();
  vi.unstubAllGlobals();
});

async function openHome() {
  await act(async () => root!.render(<AppShell />));
}
async function refresh() {
  await act(async () => currentHome().onReload?.());
}
const readNames = () => currentHome().projects.map(p => p.name);
const calls = (command: string) => state.ipc.mock.calls.filter(([name]) => name === command).map(([, args]) => args);
const setRecent = (...entries: ProjectEntry[]) => storage.set(recentKey, JSON.stringify(entries));
async function html() {
  const { default: Home } = await vi.importActual<typeof import("../features/projects/ProjectHome")>("../features/projects/ProjectHome");
  return renderToStaticMarkup(<Home {...currentHome()} />);
}

it("最近列表先呈现，逐项目补标题和缓存；坏项目不阻断其余项目或启动计时", async () => {
  const success = deferred<ReturnType<typeof info>>();
  setRecent(linked(fileA, "甲.podedit", 10), linked(fileB, "乙.M4A", 11), local("不是桌面记录"));
  state.listProjects.mockResolvedValue([local("浏览器草稿"), local("不显示样稿", 100, "live-sample")]);
  replies.projectFiles = path => path === fileA ? success.promise : Promise.reject(new Error("synthetic inaccessible"));

  await openHome();
  expect(eventLog).toEqual(["recent", fileB, fileA]);
  expect(readNames()).toEqual(["浏览器草稿", "乙", "甲"]);
  expect(currentHome().loading).toBe(true);
  expect(currentHome().error).toBe("");
  expect(await html()).toMatch(/aria-label="最近项目列表" aria-busy="true".*浏览器草稿.*乙.*甲/);
  expect(await html()).toContain('aria-label="甲 的缓存 —"');

  await act(async () => success.resolve(info("已登记标题", 1536, null)));
  expect(eventLog).toEqual(["recent", fileB, fileA, "sizes"]);
  expect(readNames()).toEqual(["浏览器草稿", "乙", "已登记标题"]);
  expect(currentHome().projects[1]).toMatchObject({ cacheBytes: undefined, storageId: undefined, name: "乙" });
  expect(currentHome().projects[2]).toMatchObject({ cacheBytes: 1536, storageId: null, name: "已登记标题" });
  expect(currentHome().loading).toBe(false);
  expect(currentHome().error).toBe("");
  expect(await html()).toContain('aria-label="已登记标题 的缓存 1.5 KB"');
  expect(state.recentLoaded).toHaveBeenCalledOnce();
  expect(state.sizesLoaded).toHaveBeenCalledOnce();
});

it("本地列表读取失败仍有桌面最近记录，重试按原流程切回完整列表", async () => {
  setRecent(linked(fileA, "原记录"));
  state.listProjects.mockRejectedValueOnce({ message: "虚构读取失败" }).mockResolvedValueOnce([local("重试成功")]);
  await openHome();
  expect(currentHome().error).toBe("读取项目失败。 虚构读取失败");
  expect(readNames()).toEqual(["原记录"]);
  expect(await html()).toContain("虚构读取失败");
  await refresh();
  expect(currentHome().error).toBe("");
  expect(readNames()).toEqual(["重试成功", "原记录"]);
  expect(eventLog).toEqual(["recent", fileA, "sizes", "recent", fileA, "sizes"]);
});

it.each(["成功", "失败"])("旧列表迟到（%s）不覆盖新列表或错误状态，也不重复请求详情", async outcome => {
  const earlier = deferred<ProjectEntry[]>();
  state.listProjects.mockReturnValueOnce(earlier.promise).mockResolvedValueOnce([local("新的列表")]);
  await openHome();
  expect(currentHome().loading).toBe(true);
  setRecent(linked(fileB, "新的桌面记录"));
  await refresh();
  expect(readNames()).toEqual(["新的列表", "新的桌面记录"]);
  expect(currentHome().loading).toBe(false);
  await act(async () => {
    if (outcome === "成功") earlier.resolve([local("迟到的旧列表")]);
    else earlier.reject(new Error("迟到的旧错误"));
  });
  expect(readNames()).toEqual(["新的列表", "新的桌面记录"]);
  expect(currentHome().error).toBe("");
  expect(calls("project_files")).toEqual([{ path: fileB }]);
  expect(eventLog).toEqual(["recent", fileB, "sizes"]);
});

it("仅报告最新列表读取失败，旧成功不能擦掉错误，点首页重试可以恢复", async () => {
  const earlier = deferred<ProjectEntry[]>();
  state.listProjects.mockReturnValueOnce(earlier.promise)
    .mockRejectedValueOnce(new Error("最新读取失败")).mockResolvedValueOnce([local("重试后")]);
  await openHome();
  await refresh();
  expect(currentHome().error).toBe("读取项目失败。 最新读取失败");
  expect(await html()).toMatch(/最新读取失败.*重试/);
  await act(async () => earlier.resolve([local("迟到的旧列表")]));
  expect(readNames()).toEqual([]);
  expect(currentHome().error).toBe("读取项目失败。 最新读取失败");
  await refresh();
  expect(readNames()).toEqual(["重试后"]);
  expect(currentHome().error).toBe("");
});

it.each(["成功", "失败"])("清缓存刷新之后，旧详情迟到（%s）不改标题、缓存或新行", async outcome => {
  const earlier = deferred<ReturnType<typeof info>>();
  replies.projectFiles = path => path === fileA && calls("project_files").length === 1 ? earlier.promise :
    path === fileA ? info("甲新标题", 1024) : info("乙新标题", 2048);
  const project = linked(fileA, "早批次甲");
  setRecent(project);
  await openHome();
  expect(readNames()).toEqual(["早批次甲"]);
  setRecent(linked(fileA, "甲", 30), linked(fileB, "乙", 20));
  await act(async () => {
    expect(await currentHome().onManage(project.id, "clear")).toBe("已清理 1 KB 缓存");
  });
  expect(calls("wave_clear_cache")).toEqual([{ path: fileA }]);
  expect(readNames()).toEqual(["甲新标题", "乙新标题"]);
  expect(currentHome().projects.map(p => p.cacheBytes)).toEqual([1024, 2048]);
  await act(async () => {
    if (outcome === "成功") earlier.resolve(info("甲旧标题", 256));
    else earlier.reject(new Error("迟到的旧详情错误"));
  });
  expect(readNames()).toEqual(["甲新标题", "乙新标题"]);
  expect(currentHome().projects.map(p => p.cacheBytes)).toEqual([1024, 2048]);
  expect(currentHome().error).toBe("");
  expect(eventLog).toEqual(["recent", fileA, "recent", fileA, fileB, "sizes"]);
});

it("旧详情先返回也不能提前结束最新批次的首次加载", async () => {
  const earlier = deferred<ReturnType<typeof info>>();
  const latest = deferred<ReturnType<typeof info>>();
  replies.projectFiles = () => calls("project_files").length === 1 ? earlier.promise : latest.promise;
  setRecent(linked(fileA, "原标题"));
  await openHome();
  await refresh();
  expect(currentHome().loading).toBe(true);
  await act(async () => earlier.resolve(info("过时标题", 500)));
  expect(readNames()).toEqual(["原标题"]);
  expect(currentHome().loading).toBe(true);
  expect(state.sizesLoaded).not.toHaveBeenCalled();
  await act(async () => latest.resolve(info("当前标题", 900)));
  expect(readNames()).toEqual(["当前标题"]);
  expect(currentHome().loading).toBe(false);
  expect(state.sizesLoaded).toHaveBeenCalledOnce();
});

it.each(["列表", "详情"])("首页卸载之后不提交迟到的%s，也不补跑查询或启动记录", async phase => {
  const listings = deferred<ProjectEntry[]>();
  const details = deferred<ReturnType<typeof info>>();
  if (phase === "列表") state.listProjects.mockReturnValueOnce(listings.promise);
  else replies.projectFiles = () => details.promise;
  setRecent(linked(fileA, "桌面记录"));
  await openHome();
  const before = phase === "列表" ? [] : ["recent", fileA];
  expect(eventLog).toEqual(before);
  await unmount();
  await act(async () => {
    if (phase === "列表") listings.resolve([local("已卸载")]);
    else details.resolve(info("已卸载", 1000));
  });
  expect(eventLog).toEqual(before);
});

it("StrictMode 重挂载后第一轮列表不能覆盖第二轮", async () => {
  const earlier = deferred<ProjectEntry[]>();
  state.listProjects.mockReturnValueOnce(earlier.promise).mockResolvedValueOnce([local("第二轮")]);
  await act(async () => root!.render(<StrictMode><AppShell /></StrictMode>));
  expect(state.listProjects).toHaveBeenCalledTimes(2);
  expect(readNames()).toEqual(["第二轮"]);
  await act(async () => earlier.resolve([local("已卸载的第一轮")]));
  expect(readNames()).toEqual(["第二轮"]);
  expect(eventLog).toEqual(["recent", "sizes"]);
});

it("浏览器首页忽略桌面最近清单，不启动原生订阅或读取原生缓存", async () => {
  state.desktop = false;
  setRecent(linked(fileA, "不应显示"));
  state.listProjects.mockResolvedValue([local("本地草稿")]);
  await openHome();
  expect(readNames()).toEqual(["本地草稿"]);
  expect(state.listen).not.toHaveBeenCalled();
  expect(state.connectDemo).not.toHaveBeenCalled();
  expect(state.ipc).not.toHaveBeenCalled();
  expect(eventLog).toEqual(["recent", "sizes"]);
});

it("原生文件订阅跨刷新保留；安装中不取待打开项目，卸载后不消费迟到的回包", async () => {
  const pending = deferred<string>();
  await openHome();
  expect(state.listen).toHaveBeenCalledOnce();
  expect(state.listen).toHaveBeenCalledWith("open-project-file", expect.any(Function));
  expect(calls("project_take_open")).toHaveLength(1);
  await refresh();
  expect(state.listen).toHaveBeenCalledOnce();
  installing = true;
  await act(async () => state.receiveOpen?.());
  expect(calls("project_take_open")).toHaveLength(1);
  installing = false;
  replies.pendingOpen = () => pending.promise;
  await act(async () => state.receiveOpen?.());
  expect(calls("project_take_open")).toHaveLength(2);
  await unmount();
  expect(state.unlisten).toHaveBeenCalledOnce();
  expect(state.disconnectDemo).toHaveBeenCalledOnce();
  await act(async () => pending.resolve(fileA));
  expect(calls("multitrack_open")).toHaveLength(0);
  expect(storage.get(recentKey)).toBeUndefined();
});

it("原生打开事件仍按原路径打开工程、登记最近记录，并在回首页刷新", async () => {
  await openHome();
  replies.pendingOpen = () => fileB;
  replies.projectFiles = () => info("原生当前标题", 1024);
  await act(async () => state.receiveOpen?.());
  expect(state.editor?.path).toBe(fileB);
  expect(calls("multitrack_open")).toEqual([{ path: fileB, create: false }]);
  expect(calls("project_files")).toEqual([{ path: fileB }]);
  expect(calls("active_project")).toEqual([{ path: null }, { path: fileB }]);
  expect(JSON.parse(storage.get(recentKey) ?? "[]")).toMatchObject([
    { id: "source-project:" + fileB, name: "原生当前标题", linked: true },
  ]);
  await act(async () => state.editor?.onHome());
  expect(calls("active_project")).toEqual([{ path: null }, { path: fileB }, { path: null }]);
  expect(state.listen).toHaveBeenCalledOnce();
  expect(calls("project_files")).toEqual([{ path: fileB }, { path: fileB }]);
  expect(readNames()).toEqual(["原生当前标题"]);
});

it("无效的桌面最近记录不影响浏览器草稿", async () => {
  storage.set(recentKey, "{无效片段");
  state.listProjects.mockResolvedValue([local("仍可查看草稿")]);
  await openHome();
  expect(readNames()).toEqual(["仍可查看草稿"]);
  expect(calls("project_files")).toEqual([]);
  expect(eventLog).toEqual(["recent", "sizes"]);
});

it("演示回调复用首页加载状态，演示进入和退出不登记最近记录或激活项目", async () => {
  const listing = deferred<ProjectEntry[]>();
  state.listProjects.mockReturnValueOnce(listing.promise);
  await openHome();
  expect(state.connectDemo).toHaveBeenCalledOnce();
  expect(state.demo?.home?.(fileA)).toBe("loading");
  await act(async () => listing.resolve([]));
  expect(state.demo?.home?.()).toBe("ready");
  await act(async () => { expect(state.demo?.home?.(fileA)).toBe("ready"); });
  expect(state.editor?.path).toBe(fileA);
  expect(storage.get(recentKey)).toBeUndefined();
  expect(calls("active_project")).toEqual([{ path: null }]);
  await act(async () => state.editor?.onHome());
  expect(state.leaveDemo).toHaveBeenCalledOnce();
  expect(state.listProjects).toHaveBeenCalledTimes(2);
  expect(state.listen).toHaveBeenCalledOnce();
  expect(state.demo?.home?.()).toBe("ready");
});

it("先完成原生工程打开才读元数据，失败仍留在首页，重试只登记成功的工程", async () => {
  await openHome();
  const denied = deferred<void>();
  replies.openProject = () => denied.promise;
  let rejected: Promise<unknown> | undefined;
  await act(async () => {
    rejected = expect(currentHome().onOpen("source-project:" + fileB)).rejects.toThrow("工程暂不可打开");
  });
  expect(calls("multitrack_open")).toEqual([{ path: fileB, create: false }]);
  expect(calls("project_files")).toHaveLength(0);
  await act(async () => {
    denied.reject(new Error("工程暂不可打开"));
    await rejected;
  });
  expect(state.editor).toBeUndefined();
  expect(storage.get(recentKey)).toBeUndefined();
  expect(calls("active_project")).toEqual([{ path: null }]);

  const admitted = deferred<void>();
  replies.openProject = () => admitted.promise;
  replies.projectFiles = () => info("原生读取的工程名", 0);
  let opened: Promise<void> | undefined;
  await act(async () => { opened = currentHome().onOpen("source-project:" + fileB); });
  expect(calls("project_files")).toHaveLength(0);
  await act(async () => { admitted.resolve(); await opened; });
  expect(calls("project_files")).toEqual([{ path: fileB }]);
  expect(state.editor?.path).toBe(fileB);
  expect(calls("active_project")).toEqual([{ path: null }, { path: fileB }]);
  expect(JSON.parse(storage.get(recentKey) ?? "[]")).toMatchObject([{ id: "source-project:" + fileB, name: "原生读取的工程名" }]);
});

it("工程缺失时选择目录，取消不写入，找不到时留在原对话框，找到后再登记激活", async () => {
  await openHome();
  let present = false;
  replies.projectFiles = () => ({ ...info("失联工程", 0), missingMedia: present ? [] : ["虚构录音.wav"] });
  await act(async () => currentHome().onOpen("source-project:" + fileB));
  expect(host.allText).toContain("虚构录音.wav");
  expect(storage.get(recentKey)).toBeUndefined();
  state.choose.mockResolvedValueOnce(null);
  await act(async () => click("选择素材目录…"));
  expect(calls("project_relink")).toEqual([]);
  await act(async () => { state.choose.mockResolvedValueOnce("/synthetic/false"); click("选择素材目录…"); });
  expect(host.allText).toContain("找不到同名且时长与音轨匹配的素材");
  expect(calls("multitrack_open")).toEqual(Array(2).fill({ path: fileB, create: false }));
  expect(calls("active_project")).toEqual([{ path: null }]);
  replies.relink = () => { present = true; return 1; };
  await act(async () => { state.choose.mockResolvedValueOnce("/synthetic/found"); click("选择素材目录…"); });
  expect(state.editor?.path).toBe(fileB);
  expect(calls("project_relink")).toEqual([{ path: fileB, folder: "/synthetic/false" }, { path: fileB, folder: "/synthetic/found" }]);
  expect(calls("active_project")).toEqual([{ path: null }, { path: fileB }]);
  expect(JSON.parse(storage.get(recentKey) ?? "[]")).toMatchObject([{ name: "失联工程" }]);
});

it("已有素材失联时暂时打开不补链，并保留原工程身份", async () => {
  await openHome();
  replies.projectFiles = () => ({ ...info("失联工程", 0), missingMedia: ["虚构录音.wav"] });
  await act(async () => currentHome().onOpen("source-project:" + fileB));
  await act(async () => click("暂时打开"));
  expect(state.editor?.path).toBe(fileB);
  expect(calls("multitrack_open")).toEqual([{ path: fileB, create: false }]);
  expect(calls("project_relink")).toEqual([]);
  expect(calls("active_project")).toEqual([{ path: null }, { path: fileB }]);
});

it("新建工程保留素材与缓存选项，取消和错误都不激活，成功才登记并进入", async () => {
  await openHome();
  await act(async () => currentHome().onImport());
  const items = [{ input: "/synthetic/recording.wav", subtitle: "/synthetic/captions.srt", stream: 1 }];
  state.choose.mockResolvedValueOnce(null);
  await act(async () => state.importSheet?.onSubmit?.("合成项目", items, true, false, 4096));
  expect(calls("project_create_in")).toEqual([]);
  state.choose.mockResolvedValue("/synthetic/parent");
  replies.create = () => { throw new Error("合成新建失败"); };
  await act(async () => {
    await expect(state.importSheet!.onSubmit!("合成项目", items, true, false, 4096)).rejects.toThrow("合成新建失败");
  });
  expect(storage.get(recentKey)).toBeUndefined();
  expect(calls("active_project")).toEqual([{ path: null }]);

  replies.create = () => fileA;
  await act(async () => state.importSheet?.onSubmit?.("合成项目", items, true, true));
  expect(calls("project_create_in")).toEqual([
    { folder: "/synthetic/parent", title: "合成项目", items, append: true, cacheBudgetMib: 4096 },
    { folder: "/synthetic/parent", title: "合成项目", items, append: true, retainPlayback: true },
  ]);
  expect(state.editor?.path).toBe(fileA);
  expect(calls("active_project")).toEqual([{ path: null }, { path: fileA }]);
});

it("首页失败的改名和删除不修改列表，删除必须沿用原令牌，另存成功才登记新路径", async () => {
  setRecent(linked(fileB, "旧工程", 1));
  await openHome();
  const id = "source-project:" + fileB;
  replies.manage = name => { if (name === "project_rename") throw new Error("假改名失败"); };
  await act(async () => { await expect(currentHome().onManage?.(id, "rename", "新名")).rejects.toThrow("假改名失败"); });
  expect(readNames()).toEqual(["旧工程"]);
  await act(async () => { await expect(currentHome().onManage?.(id, "delete")).rejects.toThrow("先确认"); });
  expect(calls("project_delete")).toHaveLength(0);
  state.save.mockResolvedValueOnce(null);
  await act(async () => currentHome().onManage?.(id, "save-as"));
  expect(calls("project_save_as")).toHaveLength(0);
  state.save.mockResolvedValueOnce("/synthetic/测试另存");
  await act(async () => currentHome().onManage?.(id, "save-as"));
  expect(calls("project_save_as")).toEqual([{ path: fileB, output: "/synthetic/测试另存.podedit" }]);
  expect(readNames()).toEqual(["测试另存", "旧工程"]);
  await act(async () => currentHome().onManage?.(id, "delete", "synthetic-receipt"));
  expect(calls("project_delete")).toEqual([{ path: fileB, token: "synthetic-receipt" }]);
  expect(readNames()).toEqual(["测试另存"]);
});

it("定位缓存、准备项目素材包和移除最近记录各走原有入口", async () => {
  setRecent(linked(fileB, "合成:工程", 1));
  await openHome();
  const id = "source-project:" + fileB;
  await act(async () => currentHome().onManage?.(id, "reveal-cache"));
  expect(calls("project_reveal")).toEqual([{ path: fileB, cache: true }]);
  state.choose.mockResolvedValueOnce(null);
  await act(async () => currentHome().onManage?.(id, "pack"));
  expect(calls("project_package")).toHaveLength(0);
  state.choose.mockResolvedValueOnce("/synthetic/output");
  await act(async () => {
    expect(await currentHome().onManage?.(id, "pack")).toBe("已打包项目和素材");
  });
  expect(calls("project_package")).toEqual([{ path: fileB, output: "/synthetic/output/合成-工程-素材包" }]);
  await act(async () => currentHome().onManage?.(id, "remove"));
  expect(calls("project_delete")).toHaveLength(0);
  expect(readNames()).toEqual([]);
});

it("追加素材表单沿用原生选择和拖入，探测错误不提交，已配对路径原样交给写入流程", async () => {
  const { default: ActualImport } = await vi.importActual<typeof import("../features/projects/import/ImportPage")>(
    "../features/projects/import/ImportPage");
  const submit = vi.fn().mockResolvedValue(undefined);
  const media = { startUs: 0, durationUs: 4_000_000, primaryStreamIndex: 0,
    tracks: [{ streamIndex: 0, title: "合成轨", startUs: 0, durationUs: 4_000_000 }] };
  replies.probe = () => { throw new Error("虚构探测失败"); };
  await act(async () => root!.render(<ActualImport append onSubmit={submit} />));
  expect(state.listenDrop).toHaveBeenCalledOnce();
  await act(async () => {
    state.choose.mockResolvedValueOnce(["/synthetic/a.wav"]);
    click("选择素材");
  });
  expect(host.allText).toContain("虚构探测失败");
  await act(async () => click("导入素材"));
  expect(submit).not.toHaveBeenCalled();
  replies.probe = () => media;
  const deliver = state.listenDrop.mock.calls[0][0];
  await act(async () => deliver({ payload: { type: "drop", paths: ["/synthetic/a.wav", "/synthetic/a.srt"] } }));
  expect(calls("project_probe")).toEqual(Array(2).fill({ input: "/synthetic/a.wav" }));
  expect(host.allText).toContain("a.srt");
  expect(host.allText).not.toContain("虚构探测失败");
  await act(async () => click("导入素材"));
  expect(submit).toHaveBeenCalledExactlyOnceWith("a", [{ input: "/synthetic/a.wav", subtitle: "/synthetic/a.srt", stream: undefined }],
    false, false, undefined);
  await unmount();
  expect(state.unlistenDrop).toHaveBeenCalledOnce();
  await act(async () => deliver({ payload: { type: "drop", paths: ["/synthetic/stale.wav"] } }));
  expect(calls("project_probe")).toHaveLength(2);
});

it("首页交接仅由用户点击触发，准备失败不声称成功", async () => {
  await openHome();
  expect(calls("connect_codex")).toHaveLength(0);
  await expect(currentHome().onConnectCodex?.()).rejects.toThrow("集成文件未就绪");
  replies.connect = () => ({ connected: true });
  expect(await currentHome().onConnectCodex?.()).toContain("已连接 Codex");
  expect(calls("connect_codex")).toEqual([undefined, undefined]);
});
