import { act, type ComponentProps } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useProjectAudio, useProjectExit } from "../features/editor/sessions/useProjectExit";
import type ConfirmationDialog from "../shared/confirmation/ConfirmationDialog";

type Dialog = ComponentProps<typeof ConfirmationDialog>;
const fixture = vi.hoisted(() => ({ ipc: vi.fn(), dialog: undefined as Dialog | undefined }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: fixture.ipc }));
vi.mock("../shared/confirmation/ConfirmationDialog", () => ({
  default: (props: Dialog) => { fixture.dialog = props; return null; },
}));

function later<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { resolve, promise };
}
const home = vi.fn();
const stop = vi.fn();
let root: Root | undefined;
let controller: ReturnType<typeof useProjectExit>;
let prepared: () => Promise<void> | undefined;
let admit: () => number | Promise<number>;
let busy: boolean;
let leave: () => void | Promise<void>;
const calls = () => fixture.ipc.mock.calls.map(([name, args]) => [name, args]);
const request = (action: Record<string, unknown>) => ["project_audio", { path: "synthetic", action }];

function Host() {
  const audio = useProjectAudio("synthetic");
  controller = useProjectExit("synthetic", audio, prepared, home);
  return controller.dialog;
}
async function mount() { await act(async () => root!.render(<Host />)); }
async function unmount() {
  const old = root;
  root = undefined;
  if (old) await act(async () => old.unmount());
}

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("HTMLIFrameElement", class {});
  const ownerDocument = Object.assign(new EventTarget(), { nodeType: 9, defaultView: window });
  vi.stubGlobal("document", { activeElement: null });
  const host = Object.assign(new EventTarget(), { nodeType: 1, tagName: "DIV", ownerDocument });
  root = createRoot(host as unknown as HTMLElement);
  fixture.dialog = undefined;
  home.mockClear(); stop.mockClear();
  prepared = () => undefined;
  admit = () => 7;
  busy = true;
  leave = () => {};
  fixture.ipc.mockReset().mockImplementation(async (name, args) => {
    if (name !== "project_audio") throw new Error("unexpected audio request: " + name);
    switch (args.action.op) {
      case "open": return admit();
      case "busy": return busy;
      case "leave": return leave();
      default: throw new Error("unexpected audio action");
    }
  });
});
afterEach(async () => {
  await unmount();
  vi.unstubAllGlobals();
});

it.each([true, false])("首页退出等待语音准备，只选择一次继续或暂停并使用当前会话：%s", async pause => {
  const readiness = later<void>();
  prepared = () => readiness.promise;
  await mount();
  await act(async () => { controller.requestHome(stop); controller.requestHome(stop); });
  expect(calls()).toEqual([request({ op: "open" })]);
  await act(async () => readiness.resolve());
  expect(fixture.dialog?.open).toBe(true);
  expect(calls()).toEqual([request({ op: "open" }), request({ op: "busy", session: 7 })]);
  expect(home).not.toHaveBeenCalled();
  const exiting = later<void>();
  leave = () => exiting.promise;
  const click = pause ? fixture.dialog?.alternative?.onClick : fixture.dialog?.onConfirm;
  await act(async () => { click?.(); click?.(); });
  expect(calls()[2]).toEqual(request({ op: "leave", session: 7, pause }));
  expect(stop).not.toHaveBeenCalled();
  await act(async () => exiting.resolve());
  expect(stop).toHaveBeenCalledOnce();
  expect(home).toHaveBeenCalledOnce();
  await unmount();
  expect(calls()).toHaveLength(3);
});

it("失败退出保留原页并提示，可用同一音频会话继续；不曾打开的迟到会话只释放一次", async () => {
  await mount();
  await act(async () => controller.requestHome(stop));
  leave = () => { throw new Error("合成释放失败"); };
  await act(async () => fixture.dialog?.onConfirm());
  expect(fixture.dialog?.error).toBe("合成释放失败");
  expect(home).not.toHaveBeenCalled();
  leave = () => {};
  await act(async () => fixture.dialog?.onConfirm());
  expect(home).toHaveBeenCalledOnce();
  expect(calls().slice(2)).toEqual(Array(2).fill(request({ op: "leave", session: 7, pause: false })));
});

it("打开未回包就卸载时，只释放迟到的旧编号，不将它当作手动暂停", async () => {
  const pending = later<number>();
  admit = () => pending.promise;
  await mount();
  await unmount();
  await act(async () => pending.resolve(19));
  expect(calls()).toEqual([request({ op: "open" }), request({ op: "leave", session: 19, pause: false })]);
  expect(home).not.toHaveBeenCalled();
});
