import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useSpeechJobs, type SpeechJob } from "../features/manuscript/speech/useSpeechJobs";
import type { SpeechEvent, TranscriptSaved } from "../features/manuscript/speech/speechEvents";

const ipc = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc, Channel: class { onmessage?: (value: SpeechEvent) => void; } }));

const target = { assetId: "synthetic-a", stream: 1 };
const running: SpeechJob = { ...target, queued: 1, running: 0, done: 0, failed: 0, cancelled: 0, review: 0 };
const paused = { ...running, paused: true };
const events = vi.fn<(path: string, event: TranscriptSaved) => Promise<void>>();
const actionCalls = () => ipc.mock.calls.filter(([name]) => name === "speech_action")
  .map(([, { path, action }]) => ({ path, ...action }));
const workerCalls = () => ipc.mock.calls.filter(([name]) => name === "speech_run").map(([, args]) => args as {
  path: string; session: number; speechEvents: { onmessage(event: SpeechEvent): void };
});
let root: Root;
let queue: ReturnType<typeof useSpeechJobs>;
let status: () => SpeechJob[] | Promise<SpeechJob[]>;
let nextStatus: SpeechJob[];
let pauseResult: () => SpeechJob[] | Promise<SpeechJob[]>;
let startWorker: (path: string) => unknown;
function Host({ path, serial }: { path: string; serial: number }) {
  queue = useSpeechJobs(path, serial, event => events(path, event));
  return null;
}
function open(path = "A", serial = 7) {
  return act(async () => root.render(<Host path={path} serial={serial} />));
}
function later<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { resolve, promise };
}
beforeEach(() => {
  vi.useFakeTimers();
  events.mockReset().mockResolvedValue(undefined);
  status = () => nextStatus;
  nextStatus = [running];
  pauseResult = () => nextStatus = [paused];
  startWorker = () => new Promise(() => {});
  const win = new EventTarget();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("window", Object.assign(win, {
    setTimeout, clearTimeout, setInterval, clearInterval, HTMLIFrameElement: class {},
  }));
  vi.stubGlobal("requestAnimationFrame", (frame: () => void) => setTimeout(frame, 16));
  vi.stubGlobal("cancelAnimationFrame", clearTimeout);
  const ownerDocument = Object.assign(new EventTarget(), { nodeType: 9, defaultView: window });
  const host = Object.assign(new EventTarget(), { nodeType: 1, tagName: "DIV", ownerDocument });
  root = createRoot(host as unknown as HTMLElement);
  ipc.mockReset().mockImplementation(async (name, args) => {
    if (name === "speech_run") return startWorker(args.path);
    if (name !== "speech_action") throw new Error("unexpected request");
    switch (args.action.op) {
      case "status": return status();
      case "pause": return pauseResult();
      case "resume": return nextStatus = [running];
      case "cues": return [{ ...target, cueId: "q1", state: "review" }];
      case "repair_review": return { alignment: 2, seams: 1 };
      case "retry_cues": case "prepare": case "editor": case "budget": case "focus": return undefined;
      case "models": return { transcribe: "synthetic model" };
      default: throw new Error("wrong speech request: " + args.action.op);
    }
  });
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.restoreAllMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("语音队列读写保留准备与租约顺序，暂停时旧状态不能覆盖，恢复和复核使用精确请求", async () => {
  await open();
  expect(actionCalls().slice(0, 5)).toEqual([
    { path: "A", op: "models" }, { path: "A", op: "prepare" }, { path: "A", op: "editor", active: true },
    { path: "A", op: "status" }, { path: "A", op: "cues" },
  ]);
  expect(workerCalls().map(({ path, session }) => ({ path, session }))).toEqual([{ path: "A", session: 7 }]);
  const stale = later<SpeechJob[]>();
  status = () => { status = () => nextStatus; return stale.promise; };
  await act(async () => { await vi.advanceTimersByTimeAsync(850); });
  await act(async () => {
    expect(await queue.control(target, "pause")).toEqual(paused);
    stale.resolve([running]);
  });
  expect(queue.jobs).toEqual([paused]);
  await act(async () => {
    expect(await queue.control(target, "resume")).toEqual(running);
    expect(await queue.repairReview(target, "align")).toEqual({ alignment: 2, seams: 1 });
    await queue.retryCues([{ ...target, cueId: "q1" }, { ...target, cueId: "q1" }, { ...target, cueId: "q2" }]);
  });
  expect(actionCalls().filter(({ op }) => ["pause", "resume", "repair_review", "retry_cues"].includes(op))).toEqual([
    { path: "A", ...target, op: "pause" }, { path: "A", ...target, op: "resume" },
    { path: "A", ...target, op: "repair_review", stage: "align" },
    { path: "A", ...target, op: "retry_cues", cueIds: ["q1", "q2"] },
  ]);
});

it("切换项目时关闭旧租约与队列读回调，按 change 而非 edit revision 合并后台文稿提交", async () => {
  await open();
  const old = workerCalls()[0].speechEvents;
  await act(async () => {
    old.onmessage({ phase: "transcriptSaved", revision: 4, change: 5 });
    old.onmessage({ phase: "transcriptSaved", revision: 4, change: 6 });
    await vi.advanceTimersByTimeAsync(16);
  });
  expect(events.mock.calls).toEqual([["A", { phase: "transcriptSaved", revision: 4, change: 6 }]]);
  await open("B", 8);
  const current = workerCalls()[1].speechEvents;
  await act(async () => {
    old.onmessage({ phase: "transcriptSaved", revision: 9, change: 99 });
    current.onmessage({ phase: "transcriptSaved", revision: 4, change: 7 });
    await vi.advanceTimersByTimeAsync(16);
  });
  expect(events.mock.calls[1]).toEqual(["B", { phase: "transcriptSaved", revision: 4, change: 7 }]);
  expect(events).toHaveBeenCalledTimes(2);
  expect(actionCalls().filter(({ op }) => op === "editor")).toEqual([
    { path: "A", op: "editor", active: true }, { path: "A", op: "editor", active: false },
    { path: "B", op: "editor", active: true },
  ]);
});

it("工作进程忙重试沿用同一事件通道，换工程后停止旧轮重试", async () => {
  startWorker = path => {
    if (path === "A") throw { code: "PROJECT_BUSY" };
    return new Promise(() => {});
  };
  await open();
  await act(async () => { await vi.advanceTimersByTimeAsync(249); });
  expect(workerCalls()).toHaveLength(1);
  await act(async () => { await vi.advanceTimersByTimeAsync(1); });
  expect(workerCalls()).toHaveLength(2);
  expect(workerCalls()[0].speechEvents).toBe(workerCalls()[1].speechEvents);
  await open("B", 8);
  await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
  expect(workerCalls().map(({ path }) => path)).toEqual(["A", "A", "B"]);
  expect(workerCalls()[2].speechEvents).not.toBe(workerCalls()[0].speechEvents);
});

it("续租不重复启动工作进程，播放预算维持 650ms 冷却，跳听保留最新焦点并取消旧工程焦点", async () => {
  await open();
  await act(async () => { await vi.advanceTimersByTimeAsync(11999); });
  expect(actionCalls().filter(({ op }) => op === "editor")).toHaveLength(1);
  await act(async () => { await vi.advanceTimersByTimeAsync(1); });
  expect(actionCalls().filter(({ op }) => op === "editor")).toHaveLength(2);
  expect(workerCalls()).toHaveLength(1);

  let now = 1000;
  vi.spyOn(performance, "now").mockImplementation(() => now);
  queue.protectPlayback();
  now += 649;
  queue.protectPlayback();
  now++;
  queue.protectPlayback();
  expect(actionCalls().filter(({ op }) => op === "budget")).toEqual(Array(2).fill({ path: "A", op: "budget", busy: true }));
  queue.focus(target, 300);
  queue.focus(target, 500);
  queue.focus(target, 8_100_000.2);
  await act(async () => { await vi.advanceTimersByTimeAsync(119); });
  expect(actionCalls().filter(({ op }) => op === "focus")).toHaveLength(0);
  await act(async () => { await vi.advanceTimersByTimeAsync(1); });
  expect(actionCalls().filter(({ op }) => op === "focus")).toEqual([{ path: "A", op: "focus", ...target, atUs: 8_100_000 }]);
  queue.focus(target, 16_100_000);
  await open("B", 8);
  await act(async () => { await vi.advanceTimersByTimeAsync(120); });
  expect(actionCalls().filter(({ op }) => op === "focus")).toHaveLength(1);
});
