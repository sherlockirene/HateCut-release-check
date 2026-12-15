import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { StoragePlan } from "../../../platform/nativeStorage";
import type { ProjectEntry } from "../../../platform/projects";
import StorageDialog from "./StorageDialog";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
const lastRequest = () => invoke.mock.calls[invoke.mock.calls.length - 1];

// Real React tree/effects and event callbacks, with only the host APIs this
// dialog needs. This does not emulate WebKit layout, native modal focus, or IPC.
class Element extends EventTarget {
  nodeType = 1;
  namespaceURI: string;
  tagName: string;
  nodeName: string;
  parentNode: Element | null = null;
  children: Element[] = [];
  attrs = new Map<string, string>();
  private text = "";
  private ticked = false;
  readonly style = {};
  open = false;
  disabled = false;
  type = "";
  constructor(readonly ownerDocument: TestDocument, name: string, namespace = "http://www.w3.org/1999/xhtml") {
    super();
    this.namespaceURI = namespace;
    this.nodeName = this.tagName = name.toUpperCase();
  }
  get textContent(): string {
    return this.text + this.children.map(child => child.textContent).join("");
  }
  set textContent(value: string) {
    for (const child of this.children) child.parentNode = null;
    this.children = [];
    this.text = value;
  }
  set nodeValue(value: string) { this.text = value; }
  get checked() { return this.ticked; }
  set checked(value: boolean) { this.ticked = value; }
  toggleAsBrowser() { this.ticked = !this.ticked; }
  get firstChild() { return this.children[0] ?? null; }
  appendChild(child: Element) { return this.insertBefore(child, null); }
  insertBefore(child: Element, before: Element | null) {
    child.parentNode?.removeChild(child);
    child.parentNode = this;
    this.children.splice(before ? this.children.indexOf(before) : this.children.length, 0, child);
    return child;
  }
  removeChild(child: Element) {
    this.children.splice(this.children.indexOf(child), 1);
    child.parentNode = null;
    return child;
  }
  setAttribute(name: string, value: string) {
    this.attrs.set(name, String(value));
    if (name === "disabled") this.disabled = true;
    if (name === "type") this.type = value;
  }
  setAttributeNS(_: string, name: string, value: string) { this.setAttribute(name, value); }
  getAttribute(name: string) { return this.attrs.get(name) ?? null; }
  removeAttribute(name: string) {
    this.attrs.delete(name);
    if (name === "disabled") this.disabled = false;
  }
  find(predicate: (element: Element) => boolean): Element | undefined {
    for (const child of this.children) {
      const found = predicate(child) ? child : child.find(predicate);
      if (found) return found;
    }
  }
  querySelector(selector: string) {
    return this.find(element => selector === "h2" ? element.tagName === "H2" :
      selector === "[data-storage-safe]" ? element.attrs.has("data-storage-safe") :
      selector === ".storage-body" ? element.getAttribute("class")?.split(" ").includes("storage-body") === true : false);
  }
  focus() { this.ownerDocument.activeElement = this; }
  scrollTo() {}
  showModal() { this.open = true; }
  close() {
    this.open = false;
    fire(this, this, "close");
  }
}
class TestDocument extends EventTarget {
  nodeType = 9;
  defaultView = globalThis;
  body = new Element(this, "body");
  activeElement = this.body;
  createElement(name: string) { return new Element(this, name); }
  createElementNS(namespace: string, name: string) { return new Element(this, name, namespace); }
  createTextNode(text: string) {
    const node = this.createElement("#text");
    node.nodeType = 3;
    node.nodeValue = text;
    return node;
  }
}
function fire(target: Element, receiver: Element, type: string) {
  const event = new Event(type, { bubbles: type === "click", cancelable: true });
  Object.defineProperty(event, "target", { value: target });
  receiver.dispatchEvent(event);
  return event;
}

const items: StoragePlan["items"] = [
  { id: "downloads", name: "测试下载", note: "可重建", group: "clear", paths: ["/fixture/download"], bytes: 1024 },
  { id: "project:p", name: "测试工程缓存", note: "可重建", group: "clear", paths: ["/fixture/cache"], bytes: 2048 },
  { id: "locked", name: "Codex 技能", note: "保留", group: "locked", paths: ["/fixture/skills"], bytes: 4096 },
];
const ids = Array.from({ length: 256 }, (_, i) => "fixture-" + i);
const projects: ProjectEntry[] = [
  { id: "local", name: "未链接", updated: 0, storageId: "not-linked", linked: false },
  { id: "missing", name: "没有标识", updated: 0, linked: true },
  ...[...ids, "overflow"].map(storageId => ({ id: storageId, name: "测试工程", updated: 0, storageId, linked: true })),
];
const inventory = { items, bytes: 5120, projectBytes: 2048 };
const preview = { items: items.slice(0, 2), bytes: 3072, applied: false, token: "opaque-clean" };
const receipt = { ...preview, applied: true, token: undefined, results: [
  { id: items[0].id, name: items[0].name, success: true, message: null },
  { id: items[1].id, name: items[1].name, success: false, message: "请退出其他实例" },
] };
const request = (op: string, { apply = false, selected = [] as string[], token = null as string | null } = {}) =>
  ["storage_action", { op, apply, selected, projects: ids, token }];

let root: Root;
let host: Element;
let document: TestDocument;
const refresh = vi.fn();
beforeEach(() => {
  invoke.mockReset();
  refresh.mockReset();
  document = new TestDocument();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("document", document);
  vi.stubGlobal("HTMLIFrameElement", class {});
  host = document.createElement("div");
  root = createRoot(host as unknown as HTMLElement);
});

afterEach(async () => {
  await act(async () => root.unmount());
  vi.unstubAllGlobals();
});

function required(predicate: (element: Element) => boolean) {
  const element = host.find(predicate);
  if (!element) throw new Error("Expected dialog control; got: " + host.textContent);
  return element;
}
const getButton = (label: string) => required(element => element.tagName === "BUTTON" &&
  (element.textContent === label || element.getAttribute("aria-label") === label));
const getDialog = () => required(element => element.tagName === "DIALOG");
const click = (element: Element) => fire(element, host, "click");
const press = (label: string) => act(async () => { click(getButton(label)); });

async function open() {
  await act(async () => root.render(<StorageDialog disabled={false} projects={projects} onRefresh={refresh} />));
  await press("存储与卸载");
}
async function choose(...names: string[]) {
  for (const name of names) {
    const input = required(element => element.tagName === "INPUT" && element.getAttribute("aria-label") === name);
    await act(async () => { input.toggleAsBrowser(); click(input); });
  }
}
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}

it("只预览所选项，确认透传原令牌；同一确认无论点几次只提交一次、刷新一次", async () => {
  const mutation = deferred<typeof receipt>();
  invoke.mockResolvedValueOnce(inventory).mockResolvedValueOnce(preview)
    .mockReturnValueOnce(mutation.promise).mockResolvedValueOnce(inventory);
  await open();
  expect(getButton("查看清理清单").disabled).toBe(true);
  expect(host.find(node => node.tagName === "INPUT" && node.getAttribute("aria-label") === "Codex 技能")).toBeUndefined();
  await choose("测试下载", "测试工程缓存");
  await press("查看清理清单");
  const picked = ["downloads", "project:p"];
  expect(invoke.mock.calls).toEqual([request("inspect"), request("clean", { selected: picked })]);
  expect(refresh).not.toHaveBeenCalled();
  expect(host.textContent).toContain("请核对清理范围");
  const confirm = getButton("确认清理");
  await act(async () => { click(confirm); click(confirm); });
  expect(lastRequest()).toEqual(request("clean", { apply: true, selected: picked, token: "opaque-clean" }));
  expect(invoke).toHaveBeenCalledTimes(3);
  expect(host.textContent).toContain("正在清理所选项目");
  expect(refresh).not.toHaveBeenCalled();
  await act(async () => mutation.resolve(receipt));
  expect(invoke.mock.calls).toEqual([
    request("inspect"), request("clean", { selected: picked }),
    request("clean", { selected: picked, apply: true, token: "opaque-clean" }), request("inspect"),
  ]);
  expect(refresh).toHaveBeenCalledOnce();
  expect(host.textContent).toContain("部分项目未完成 · 1 / 2");
  expect(host.textContent).toContain("测试工程缓存：请退出其他实例");
  expect(host.textContent).toContain("尚未选择");
});

it("清理已返回回执但重新检查失败，保留完成情况，重试只重新检查", async () => {
  invoke.mockResolvedValueOnce(inventory).mockResolvedValueOnce(preview)
    .mockResolvedValueOnce(receipt).mockRejectedValueOnce(new Error("模拟检查失败"))
    .mockResolvedValueOnce(inventory);
  await open();
  await choose("测试下载", "测试工程缓存");
  await press("查看清理清单");
  await press("确认清理");
  expect(host.textContent).toContain("测试下载：已完成；测试工程缓存：请退出其他实例。刷新占用失败，请重新检查。");
  expect(refresh).toHaveBeenCalledOnce();
  await press("重新检查");
  expect(invoke.mock.calls.slice(-2)).toEqual([request("inspect"), request("inspect")]);
  expect(invoke.mock.calls.filter(([, value]) => value.apply)).toHaveLength(1);
  expect(refresh).toHaveBeenCalledOnce();
  expect(host.textContent).toContain("尚未选择");
});

it("原生拒绝过期清单时显示原诊断，不自动再确认", async () => {
  const message = "清单已过期或文件状态已变化，请重新检查。";
  invoke.mockResolvedValueOnce(inventory).mockResolvedValueOnce(preview)
    .mockRejectedValueOnce({ code: "STORAGE_CHANGED", message }).mockResolvedValueOnce(inventory);
  await open();
  await choose("测试下载", "测试工程缓存");
  await press("查看清理清单");
  await press("确认清理");
  expect(host.textContent).toContain(message);
  expect(lastRequest()).toEqual(request("clean", {
    selected: ["downloads", "project:p"], apply: true, token: "opaque-clean",
  }));
  await press("重新检查");
  expect(lastRequest()).toEqual(request("inspect"));
  expect(invoke.mock.calls.filter(([, args]) => args.apply)).toHaveLength(1);
  expect(refresh).not.toHaveBeenCalled();
});

it("已有清理回执而首页刷新回调同步失败时，显示错误且不重跑清理", async () => {
  invoke.mockResolvedValueOnce(inventory).mockResolvedValueOnce(preview)
    .mockResolvedValueOnce(receipt).mockResolvedValueOnce(inventory);
  refresh.mockImplementationOnce(() => { throw new Error("模拟首页刷新失败"); });
  await open();
  await choose("测试下载", "测试工程缓存");
  await press("查看清理清单");
  await press("确认清理");
  expect(host.textContent).toContain("模拟首页刷新失败");
  expect(invoke.mock.calls.map(([, value]) => value.op)).toEqual(["inspect", "clean", "clean"]);
  await press("重新检查");
  expect(lastRequest()).toEqual(request("inspect"));
  expect(invoke.mock.calls.filter(([, args]) => args.apply)).toHaveLength(1);
  expect(refresh).toHaveBeenCalledOnce();
});

it("空清单不能确认，有项目但没有预览令牌也不会请求清理", async () => {
  invoke.mockResolvedValueOnce(inventory).mockResolvedValueOnce({ items: [], bytes: 0 })
    .mockResolvedValueOnce(inventory).mockResolvedValueOnce({ ...preview, token: undefined });
  await open();
  await choose("测试下载");
  await press("查看清理清单");
  expect(getButton("确认清理").disabled).toBe(true);
  await press("取消");
  await press("查看清理清单");
  await press("确认清理");
  expect(invoke.mock.calls.map(([, value]) => value.apply)).toEqual([false, false, false, false]);
  expect(refresh).not.toHaveBeenCalled();
});

it.each([
  ["reset", "重置应用数据", "保留应用程序。"],
  ["uninstall", "退出并卸载", "当前应用也会被删除。"],
])("%s 按原生路径条目预览、命中原令牌并等待应用退出", async (op, label, consequence) => {
  const raw = { items: [{ path: "/fixture/app-data", name: "测试应用数据", bytes: 1024 }], bytes: 1024, applied: false };
  invoke.mockResolvedValueOnce(inventory).mockResolvedValueOnce({ ...raw, token: "opaque-" + op }).mockResolvedValueOnce(raw);
  await open();
  await press(label + "…");
  expect(host.textContent).toContain(consequence);
  expect(host.textContent).toContain("/fixture/app-data");
  expect(host.textContent).toContain("永久移除");
  expect(invoke.mock.calls).toEqual([request("inspect"), request(op)]);
  await press("确认" + label);
  expect(invoke.mock.calls).toEqual([request("inspect"), request(op), request(op, { apply: true, token: "opaque-" + op })]);
  expect(refresh).not.toHaveBeenCalled();
  expect(host.textContent).toContain("正在退出应用…");
  expect(getButton("关闭").disabled).toBe(true);
});

it("原生拒绝安装包操作时显示原诊断，不进行写入", async () => {
  const message = "请从本机已安装的应用内卸载，或退出后手动移到废纸篓。";
  invoke.mockResolvedValueOnce(inventory).mockRejectedValueOnce({ code: "STORAGE_BUNDLE", message });
  await open();
  await press("退出并卸载…");
  expect(host.textContent).toContain(message);
  expect(invoke.mock.calls).toEqual([request("inspect"), request("uninstall")]);
  expect(refresh).not.toHaveBeenCalled();
});

it("检查中阻止原生 cancel，检查完成与关闭时把焦点交给安全按钮和入口", async () => {
  const pending = deferred<typeof inventory>();
  invoke.mockReturnValueOnce(pending.promise);
  await open();
  const dialog = getDialog();
  expect(document.activeElement.tagName).toBe("H2");
  expect(fire(dialog, dialog, "cancel").defaultPrevented).toBe(true);
  await act(async () => pending.resolve(inventory));
  expect(document.activeElement).toBe(getButton("完成"));
  expect(fire(dialog, dialog, "cancel").defaultPrevented).toBe(false);
  await press("完成");
  expect(dialog.open).toBe(false);
  expect(document.activeElement).toBe(getButton("存储与卸载"));
});
