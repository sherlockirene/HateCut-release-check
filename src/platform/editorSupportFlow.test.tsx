import { act, type ComponentProps } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import ProjectSnapshots from "../features/editor/sessions/ProjectSnapshots";
import { useRetainedPlayback } from "../features/editor/useRetainedPlayback";
import { useLiveProject, type LiveSnapshot } from "../features/editor/sessions/liveSync";
import AgentDebugMenu from "../features/editor/activity/AgentDebugMenu";
import SpeechPerformance from "../features/editor/activity/SpeechPerformance";
import TaskTimings from "../features/manuscript/speech/TaskTimings";
import type ConfirmationDialog from "../shared/confirmation/ConfirmationDialog";
import type { MediaAsset } from "../shared/multitrack";
import { mountPanelFixture } from "./nativePanelFixture";

type Confirmation = ComponentProps<typeof ConfirmationDialog>;
const fixture = vi.hoisted(() => ({ ipc: vi.fn(), confirm: undefined as Confirmation | undefined }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: fixture.ipc, Channel: class { onmessage?: (value: unknown) => void; } }));
vi.mock("../shared/confirmation/ConfirmationDialog", () => ({
  default: (props: Confirmation) => { fixture.confirm = props; return null; },
}));
function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { resolve, reject, promise };
}
let panel: ReturnType<typeof mountPanelFixture>;
const calls = (cmd: string) => fixture.ipc.mock.calls.filter(([name]) => name === cmd).map(([, args]) => args);
const press = (label: string) => act(async () => panel.click(label));
beforeEach(() => {
  vi.useFakeTimers();
  fixture.ipc.mockReset();
  fixture.confirm = undefined;
  panel = mountPanelFixture();
});
afterEach(async () => { await panel.unmount(); vi.useRealTimers(); vi.unstubAllGlobals(); });

it("快照恢复只使用确认时的版本，冲突不提交到界面，成功先通知再重新读取清单", async () => {
  const snapshot = { id: 7, parentId: null, lineageKnown: true, active: false, name: "合成快照",
    createdMs: 1, addedBytes: 12, durationFrames: 48_000, transcriptionPending: 1, alignmentPending: 2 };
  const history: string[] = [];
  let fail = true;
  const onRestore = vi.fn(async () => { history.push("read-document"); });
  fixture.ipc.mockImplementation(async (command, { action }) => {
    expect(command).toBe("project_snapshot");
    history.push(action.op);
    if (action.op === "list") return [snapshot];
    if (fail) throw { code: "VERSION_CONFLICT", message: "合成版本冲突" };
    return { revision: 13, change: 15 };
  });
  await panel.render(<ProjectSnapshots path="synthetic" revision={7} onRestore={onRestore} />);
  await act(async () => panel.toggle("工程快照列表", "open"));
  expect(panel.element.allText).toContain("合成快照");
  await press("恢复");
  await panel.render(<ProjectSnapshots path="synthetic" revision={12} onRestore={onRestore} />);
  await act(async () => fixture.confirm?.onConfirm());
  expect(fixture.confirm?.error).toBe("合成版本冲突");
  expect(calls("project_snapshot")).toEqual([
    { path: "synthetic", action: { op: "list" } },
    { path: "synthetic", action: { op: "restore", id: 7, revision: 7 } },
  ]);
  expect(onRestore).not.toHaveBeenCalled();
  fail = false;
  await act(async () => fixture.confirm?.onOpenChange?.(false));
  await press("恢复");
  await act(async () => fixture.confirm?.onConfirm());
  expect(onRestore).toHaveBeenCalledExactlyOnceWith({ revision: 13, change: 15 });
  expect(calls("project_snapshot").slice(-2)).toEqual([
    { path: "synthetic", action: { op: "restore", id: 7, revision: 12 } },
    { path: "synthetic", action: { op: "list" } },
  ]);
  expect(history).toEqual(["list", "restore", "restore", "read-document", "list"]);
});

const asset: MediaAsset = { id: "source", path: "synthetic.wav", alignmentStatus: "ready", alignedStreams: [0],
  media: { durationUs: 5_000_000, startUs: 0, primaryStreamIndex: 0, tracks: [{ streamIndex: 0, startUs: 0, durationUs: 5_000_000, title: "mix" }] } };
function Retained({ session, path, assets }: { session: number; path: string; assets: MediaAsset[] }) {
  return useRetainedPlayback(path, session, true, assets);
}
it("全量缓存按项目和会话只订阅一次，丢弃旧进度，失败显示同会话重试", async () => {
  const first = deferred<unknown>(), second = deferred<unknown>(), third = deferred<unknown>();
  const replies = [first, second, third];
  fixture.ipc.mockImplementation(async () => replies.shift()!.promise);
  await panel.render(<Retained session={1} path="A" assets={[asset]} />);
  const retained = () => calls("project_retain_playback");
  await panel.render(<Retained session={1} path="A" assets={[{ ...asset, alignedStreams: [] }]} />);
  expect(retained()).toHaveLength(1);
  const old = retained()[0].events;
  await act(async () => old.onmessage({ totalBytes: 100, readyBytes: 48, complete: false }));
  expect(panel.element.allText).toContain("48%");
  await panel.render(<Retained session={2} path="B" assets={[asset]} />);
  await act(async () => {
    old.onmessage({ totalBytes: 100, readyBytes: 99, complete: false });
    first.resolve(null);
    second.reject(new Error("合成缓存失败"));
  });
  expect(panel.element.allText).toContain("合成缓存失败");
  expect(panel.element.allText).not.toContain("99%");
  await press("重试补全");
  await act(async () => third.resolve({ totalBytes: 100, readyBytes: 100, complete: true }));
  expect(panel.element.allText).toContain("已就绪 100%");
  expect(retained().map(({ path, session }) => [path, session])).toEqual([["A", 1], ["B", 2], ["B", 2]]);
});

const meter = { ms: 100, running: 0, count: 1 };
const timing = (elapsedMs: number) => ({ state: "finished", elapsedMs,
  stages: { prepare: meter, vad: meter, transcribe: meter, align: meter, annotate: meter, punctuate: meter }, waveform: meter });
it("普通任务总耗时只在可见时读取，换工程忽略迟到回包并按原节奏刷新", async () => {
  const old = deferred<unknown>();
  fixture.ipc.mockImplementation(async (_, args) => args.path === "A" ? old.promise : timing(2300));
  await panel.render(<TaskTimings path="A" visible={false} />);
  expect(calls("speech_action")).toEqual([]);
  await panel.render(<TaskTimings path="A" visible />);
  await panel.render(<TaskTimings path="B" visible />);
  await act(async () => old.resolve(timing(12_300)));
  expect(panel.element.allText).toContain("2.30 秒");
  expect(panel.element.allText).not.toContain("12.30");
  expect(calls("speech_action")).toEqual([
    { path: "A", action: { op: "timings" } }, { path: "B", action: { op: "timings" } },
  ]);
  await act(async () => { await vi.advanceTimersByTimeAsync(850); });
  expect(calls("speech_action")).toHaveLength(3);
  await panel.render(<TaskTimings path="B" visible={false} />);
  await act(async () => { await vi.advanceTimersByTimeAsync(1700); });
  expect(calls("speech_action")).toHaveLength(3);
});

const draft = { order: [], deleted: [], moved: [], placements: {} };
const liveSeed = (change: number): LiveSnapshot => ({
  change, revision: change, intents: [], canUndo: false, canRedo: false, draft,
  data: { marks: [], source: { start: 0, end: 1 }, clips: [], groups: [], paragraphStarts: [], initialDraft: draft },
});
let live: ReturnType<typeof useLiveProject>;
const liveSession = { path: "synthetic", snapshot: liveSeed(1) };
function Live() { live = useLiveProject(liveSession, true); return null; }
it("旧会话协议按 change 读回，写入冲突不接受新版本也不重试", async () => {
  let stop = false;
  fixture.ipc.mockImplementation(async (_, { request }) => {
    if (request.op === "since") return liveSeed(2);
    if (stop) throw { code: "VERSION_CONFLICT", message: "合成冲突" };
    return liveSeed(3);
  });
  await panel.render(<Live />);
  expect(live.snapshot?.change).toBe(2);
  stop = true;
  await act(async () => { expect(await live.write({ op: "undo", revision: 2 })).toBe(false); });
  expect(live.snapshot?.change).toBe(2);
  expect(live.error).toBe("合成冲突");
  stop = false;
  await act(async () => { expect(await live.write({ op: "undo", revision: 2 })).toBe(true); });
  expect(live.snapshot?.change).toBe(3);
  expect(calls("live_action")).toEqual([
    { path: "synthetic", request: { op: "since", change: 1 } },
    ...Array(2).fill({ path: "synthetic", request: { op: "undo", revision: 2 } }),
  ]);
});

it("开发面板在展开时读取本工程文件，复制失败只提示错误", async () => {
  fixture.ipc.mockImplementation(async (cmd) => {
    if (cmd === "agent_debug_files") return { progress: true, sessions: [] };
    throw new Error("合成复制失败");
  });
  await panel.render(<AgentDebugMenu path="synthetic" />);
  expect(calls("agent_debug_files")).toHaveLength(0);
  await act(async () => panel.toggle("开发", "open"));
  expect(calls("agent_debug_files")).toEqual([{ path: "synthetic" }]);
  await press("复制进度文件路径");
  expect(calls("agent_debug_action")).toEqual([{ path: "synthetic", action: "copyPath", session: undefined }]);
  expect(panel.element.allText).toContain("合成复制失败");
});

it("性能复制回显同一份原生快照，旧自动读取不可覆盖", async () => {
  const report = (meanMs: number) => ({ collecting: true, limit: 128, rows: [{
    label: "转写", backend: "合成", count: 2, firstCount: 1, meanMs, warmMeanMs: 2, p95Ms: 3, rtf: 0.1,
  }] });
  const stale = deferred<unknown>();
  let reads = 0;
  fixture.ipc.mockImplementation(async (_, { action }) => action === "read" ? ++reads === 1 ? report(12) : stale.promise : report(34));
  await panel.render(<SpeechPerformance path="synthetic" />);
  await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
  await press("复制统计");
  await act(async () => stale.resolve(report(76)));
  expect(calls("speech_performance")).toEqual(["read", "read", "copy"].map(action => ({ path: "synthetic", action })));
  expect(panel.element.allText).toContain("已复制性能统计");
  expect(panel.element.allText).toContain("34.0");
  expect(panel.element.allText).not.toContain("76.0");
});
