import { act, useEffect, type ComponentProps, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import type { MainSequenceDocument, MainTimelineRow } from "../../shared/mainSequence";
import type { MediaAsset, SourceTrack, StructureKind, TrackDocument, WaveActions } from "../../shared/multitrack";
import type ImportPage from "../projects/import/ImportPage";
import type { Mark } from "../manuscript/annotations/marks";
import { makeImportedWorkspace } from "../projects/import/importMedia";
import type { SpeechIssueAccess } from "../manuscript/speech/SpeechIssues";
import type { TranscriptSaved } from "../manuscript/speech/speechEvents";
import SharedSourceEditor from "./SharedSourceEditor";

// Run the real editor effects, snapshot projection and command callbacks. The
// visible leaves render nothing: this is a data-flow test, not a browser test.
type Editor = { waveActions: WaveActions; sequenceTimeline: Pick<MainSequenceDocument, "words"> & { rows: MainTimelineRow[]; insert(id: string, frame: number, stream?: number): void };
  onSourceMark?(mark: Mark): Promise<void>;
  onSourceStructure?(id: string, structure: StructureKind): Promise<void>;
  sourceMarks?: Mark[];
  waveformLoading: boolean;
  projectError?: string;
  sourceTrack: SourceTrack;
  trackControl?: SourceTrack;
  sourceLibrary: {
    assets: MediaAsset[];
    preview(asset: MediaAsset, stream: number): void;
    choose(id: string): void;
    add(): void;
    importSubtitle?(asset: MediaAsset, stream: number): void;
    audition?: { assetId: string; stream: number; issue?: boolean; url?: string; error?: string };
    speechIssues: SpeechIssueAccess;
  };
};
let editor: Editor;
let importSheet: ComponentProps<typeof ImportPage> | undefined;
let saved: (event: TranscriptSaved) => Promise<void>;
const speechPlayback = vi.hoisted(() => ({ protect: vi.fn(), focus: vi.fn(), control: vi.fn() }));
vi.mock("./App", () => ({ default: (props: Editor) => { editor = props; return null; } }));
vi.mock("../projects/import/ImportPage", () => ({ default: (props: ComponentProps<typeof ImportPage>) => {
  importSheet = props;
  useEffect(() => () => { importSheet = undefined; }, []);
  return null;
} }));
vi.mock("./sessions/ProjectOpening", () => ({ default: () => null }));
vi.mock("./activity/ProjectCliActivity", () => ({ ProjectCliActivity: ({ children }: { children: ReactNode }) => children }));
vi.mock("./useRetainedPlayback", () => ({ useRetainedPlayback: () => undefined }));
vi.mock("./sessions/useProjectExit", () => ({
  useProjectAudio: () => ({ key: 1 }), useProjectExit: () => ({}),
}));
vi.mock("../manuscript/speech/useSpeechJobs", () => ({
  useSpeechJobs: (_path: string, _key: number, publish: typeof saved) => {
    saved = publish;
    return { jobs: [], active: [], issues: [], protectPlayback: speechPlayback.protect, focus: speechPlayback.focus, control: speechPlayback.control };
  },
}));
vi.mock("@tauri-apps/api/core", async (original) => ({
  ...await original<typeof import("@tauri-apps/api/core")>(), invoke: vi.fn(),
  Channel: class { onmessage?: (event: unknown) => void; },
}));

function snapshot(version: number, text: string): MainSequenceDocument {
  return {
    sequenceId: "main", revision: version, change: version, audioRevision: 1,
    canUndo: true, canRedo: false, desktopCanUndo: true,
    words: text ? [{ id: "w", wordId: "source-word", clipId: "c", text, startFrame: 0,
      endFrame: 100, sourceStartFrame: 0, sourceEndFrame: 100, partial: false }] : [],
    timeline: { sampleRate: 48000, sampleCount: 100, clips: [{ id: "c", sourceId: "a",
      sourceStartFrame: 0, sourceEndFrame: 100, timelineStartFrame: 0, timelineEndFrame: 100 }] },
  };
}
const event = (version: number): TranscriptSaved => ({ phase: "transcriptSaved", revision: version, change: version });
const calls = (command: string) => vi.mocked(invoke).mock.calls.filter(([name]) => name === command).map(([, args]) => args);
function operationId(value: unknown) {
  if (!value || typeof value !== "object" || !("operationId" in value)) throw new Error("缺少操作标识");
  return value.operationId;
}
const selection = [{ id: "w", text: "剪辑", from: 0, to: 2 }];
let root: Root;
let reply: Record<string, () => unknown>;

beforeEach(() => {
  vi.useFakeTimers();
  speechPlayback.protect.mockClear();
  speechPlayback.focus.mockClear();
  speechPlayback.control.mockReset().mockResolvedValue(undefined);
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("HTMLIFrameElement", class {});
  // No child host elements. React only needs the root event targets.
  const ownerDocument = Object.assign(new EventTarget(), { nodeType: 9, defaultView: window });
  const host = Object.assign(new EventTarget(), { nodeType: 1, tagName: "DIV", ownerDocument });
  root = createRoot(host as unknown as HTMLElement);
  reply = {
    multitrack_assets: () => ({ change: 1, revision: 1, assets: [], intents: [] }),
    timeline_document: () => snapshot(1, "剪辑"),
    wave_cache_read: () => ({ ready: [] }),
    wave_play_start: () => undefined,
    wave_play_stop: () => null,
    multitrack_waveform: () => undefined,
  };
  vi.mocked(invoke).mockReset().mockImplementation(async (name) => reply[name]());
});

afterEach(async () => {
  await act(async () => root.unmount());
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function open(path = "A", paired?: ComponentProps<typeof SharedSourceEditor>["paired"], key?: string) {
  await act(async () => root.render(<SharedSourceEditor key={key} path={path} paired={paired} onHome={() => {}} />));
}

it.each(["object", "array", "buffer"])("整稿按原协议读取 UTF-8 文本：%s", async (kind) => {
  const doc = snapshot(1, "中文 Test ✂️");
  const bytes = new TextEncoder().encode(JSON.stringify(doc));
  reply.timeline_document = () => kind === "buffer" ? bytes.buffer : kind === "array" ? [...bytes] : doc;
  await open();
  expect(calls("timeline_document")).toEqual([{ path: "A" }]);
  expect(editor.sequenceTimeline.words).toEqual(doc.words);
});

it("后台增量与重复通知只读一次，增量断档才重新取整稿", async () => {
  await open();
  const change = (version: number) => ({ ...snapshot(version, "增量"), baseChange: version - 1, remove: ["w"] });
  reply.timeline_changes = () => ({ reset: false, changes: [change(2)] });
  await act(async () => { await Promise.all([saved(event(2)), saved(event(2))]); });
  expect(editor.sequenceTimeline.words[0].text).toBe("增量");
  expect(calls("timeline_document")).toHaveLength(1);
  reply.timeline_changes = () => ({ reset: false, changes: [change(4)] });
  reply.timeline_document = () => snapshot(4, "整稿");
  await act(async () => saved(event(4)));
  expect(calls("timeline_changes")).toEqual([{ path: "A", after: 1 }, { path: "A", after: 2 }]);
  expect(calls("timeline_document")).toHaveLength(2);
  expect(editor.sequenceTimeline.words[0].text).toBe("整稿");
});

it("700ms 轮询发现新版本时走同一增量通道，旧版本不会覆盖当前文稿", async () => {
  await open();
  reply.multitrack_assets = () => ({ revision: 2, change: 2, assets: [], intents: [] });
  reply.timeline_changes = () => ({ reset: false, changes: [{ ...snapshot(2, "轮询"), baseChange: 1, remove: ["w"] }] });
  await act(async () => { await vi.advanceTimersByTimeAsync(699); });
  expect(calls("timeline_changes")).toHaveLength(0);
  await act(async () => { await vi.advanceTimersByTimeAsync(1); });
  expect(calls("multitrack_assets")).toEqual([{ path: "A", known: -1 }, { path: "A", known: 1 }]);
  expect(editor.sequenceTimeline.words[0].text).toBe("轮询");
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  reply.timeline_document = () => snapshot(1, "旧稿");
  await act(async () => saved(event(3)));
  expect(editor.sequenceTimeline.words[0].text).toBe("轮询");
  expect(editor.sourceTrack.error).toContain("同步尚未完成");
});

it("切换工程后，即使旧工程的回包版本更高也不覆盖新稿", async () => {
  await open();
  let finish!: (value: unknown) => void;
  reply.timeline_changes = () => new Promise(resolve => { finish = resolve; });
  const old = saved(event(2));
  reply.timeline_document = () => snapshot(1, "新工程");
  await open("B");
  expect(editor.sequenceTimeline.words[0].text).toBe("新工程");
  await act(async () => {
    finish({ reset: false, changes: [{ ...snapshot(2, "迟到"), baseChange: 1, remove: ["w"] }] });
    await old;
  });
  expect(editor.sequenceTimeline.words[0].text).toBe("新工程");
  expect(editor.sourceTrack.error).toBe("");
});

it.each([true, false])("删字丢包先查回执，若需重试必须复用原操作 ID（已有回执：%s）", async (confirmed) => {
  await open();
  const receipt = { revision: 2, change: 2 };
  const plan = { opaque: "prepared" };
  reply.prepare_text_delete = () => plan;
  reply.apply_text_delete = () => {
    if (calls("apply_text_delete").length === 1) throw { code: "PROJECT_IO" };
    return receipt;
  };
  reply.timeline_operation = () => confirmed ? receipt : null;
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  reply.timeline_document = () => snapshot(2, "");
  await act(async () => { editor.waveActions.deleteText!(selection); });
  expect(calls("prepare_text_delete")).toEqual([
    { path: "A", selection: [{ ...selection[0], clipId: "c", wordId: "source-word" }] },
  ]);
  const commits = calls("apply_text_delete");
  expect(commits).toHaveLength(confirmed ? 1 : 2);
  expect(commits[0]).toEqual({ path: "A", plan, operationId: expect.any(String) });
  expect(calls("timeline_operation")).toEqual([{ path: "A", id: operationId(commits[0]) }]);
  if (!confirmed) expect(commits[1]).toEqual(commits[0]);
  expect(editor.sequenceTimeline.words).toEqual([]);
  expect(editor.waveActions.deleteError).toBe("");
});

it("撤销和重做保留方向与各自工程版本，命令不共享操作 ID", async () => {
  await open();
  let revision = 1;
  reply.timeline_history = () => ({ revision: ++revision, change: revision });
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  reply.timeline_document = () => snapshot(revision, "历史");
  await act(async () => editor.waveActions.undo());
  await act(async () => editor.waveActions.redo());
  const history = calls("timeline_history");
  expect(history).toEqual([
    { path: "A", revision: 1, forward: false, operationId: expect.any(String) },
    { path: "A", revision: 2, forward: true, operationId: expect.any(String) },
  ]);
  expect(operationId(history[0])).not.toBe(operationId(history[1]));
  expect(editor.waveActions.revision).toBe(3);
});

it("业务冲突不重试、不假装提交成功", async () => {
  await open();
  reply.prepare_text_delete = () => ({});
  reply.apply_text_delete = () => { throw { code: "PROJECT_CHANGED", message: "原文已变更" }; };
  await act(async () => { editor.waveActions.deleteText!(selection); });
  expect(calls("apply_text_delete")).toHaveLength(1);
  expect(calls("timeline_operation")).toHaveLength(0);
  expect(editor.waveActions.deleteError).toBe("原文已变更");
  expect(editor.sequenceTimeline.words[0].text).toBe("剪辑");
});

it.each([true, false])("回执查询失败立即停止，确认未收到也只重交一次（查询出错：%s）", async (offline) => {
  await open();
  reply.prepare_text_delete = () => ({});
  reply.apply_text_delete = () => { throw new Error("未收到回复"); };
  reply.timeline_operation = () => {
    if (offline) throw new Error("无法查询");
    return null;
  };
  await act(async () => { editor.waveActions.deleteText!(selection); });
  expect(calls("apply_text_delete")).toHaveLength(offline ? 1 : 2);
  expect(calls("timeline_operation")).toHaveLength(offline ? 1 : 2);
  expect(editor.waveActions.deleteError).toContain("暂时无法确认");
  expect(editor.waveActions.pendingDeletes).toEqual([]);
  expect(editor.sequenceTimeline.words[0].text).toBe("剪辑");
});

it("新素材试听取代尚未返回的试听，切换工程撤销原音频 URL", async () => {
  const createObjectURL = vi.fn((_blob: Blob) => "blob:current-audio");
  const revokeObjectURL = vi.fn();
  vi.stubGlobal("URL", Object.assign(class extends URL {}, { createObjectURL, revokeObjectURL }));
  const media = (id: string, durationUs: number): MediaAsset => ({
    id, path: id + ".wav", alignmentStatus: "pending", alignedStreams: [],
    media: { startUs: null, durationUs, primaryStreamIndex: 0, tracks: [] },
  });
  const old = media("first", 50_000_000);
  const current = media("second", 5_000_000);
  let answer!: (bytes: number[]) => void;
  reply.multitrack_preview = () => new Promise<number[]>(resolve => { answer = resolve; });
  await open();
  await act(async () => { editor.sourceLibrary.preview(old, 2); });
  expect(editor.sourceLibrary.audition).toEqual({ assetId: "first", stream: 2, issue: false });
  reply.multitrack_preview = () => [1, 2, 3];
  await act(async () => { editor.sourceLibrary.preview(current, 1); });
  expect(editor.sourceLibrary.audition).toEqual({
    assetId: "second", stream: 1, issue: false, url: "blob:current-audio",
  });
  expect(calls("multitrack_preview")).toEqual([
    { path: "A", assetId: "first", stream: 2, startUs: 0, endUs: 12_000_000, review: false },
    { path: "A", assetId: "second", stream: 1, startUs: 0, endUs: 5_000_000, review: false },
  ]);
  await act(async () => answer([9]));
  expect(createObjectURL).toHaveBeenCalledTimes(1);
  expect(createObjectURL.mock.calls[0][0].type).toBe("audio/wav");
  expect(editor.sourceLibrary.audition?.assetId).toBe("second");
  await open("B");
  expect(revokeObjectURL).toHaveBeenCalledExactlyOnceWith("blob:current-audio");
});

function playbackAsset(id: string): MediaAsset {
  return {
    id, path: id + ".wav", alignmentStatus: "pending", alignedStreams: [],
    media: { startUs: 0, durationUs: 10_000_000, primaryStreamIndex: 0,
      tracks: [0, 1].map(streamIndex => ({ streamIndex, title: null, startUs: 0, durationUs: 10_000_000 })),
    },
  };
}
function playbackDocument(revision = 1, audioRevision = 1, cutFrames = 0): MainSequenceDocument {
  const doc = snapshot(revision, "");
  return { ...doc, audioRevision,
    timeline: {
      ...doc.timeline, sampleCount: 480_000 - cutFrames,
      clips: [{ ...doc.timeline.clips[0], timelineEndFrame: 480_000 - cutFrames, sourceStartFrame: cutFrames, sourceEndFrame: 480_000 }],
    },
  };
}
function setupPlayback(assets = [playbackAsset("a")]) {
  reply.timeline_document = () => playbackDocument();
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  reply.multitrack_assets = () => ({ change: 1, revision: 1, assets, intents: [] });
}
function late<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}
type StartCall = { path: string; assetId: string | null; id: number; request: { revision: number; audioRevision: number; startUs: number; original: boolean; stream: number | null };
  cacheEvents: { onmessage(event: Array<{ assetId: string; stream: number; source: { start: number; end: number } }>): void } };
const starts = () => calls("wave_play_start") as StartCall[];
const state = (positionUs: number, phase = "playing", underruns = 0) => ({ phase, positionUs, underruns, caching: [] });

it("连续跳播只接受最新状态和缓存事件，核对原生请求路径与位置", async () => {
  setupPlayback();
  const oldStatus = late<ReturnType<typeof state>>();
  const oldStart = late<void>();
  reply.wave_play_start = () => starts().length === 2 ? oldStart.promise : undefined;
  reply.wave_play_status = () => calls("wave_play_status").length === 1 ? oldStatus.promise : state(3_250_000);
  await open();
  await act(async () => editor.sourceTrack.play(1));
  await act(async () => editor.sourceTrack.seek(2));
  await act(async () => editor.sourceTrack.seek(3));
  const [a, b, c] = starts();
  expect(a.id < b.id && b.id < c.id).toBe(true);
  expect(starts().map(({ path, assetId, request }) => ({ path, assetId, request }))).toEqual([1, 2, 3].map(seconds => ({
    path: "A", assetId: null, request: { revision: 1, audioRevision: 1, startUs: seconds * 1_000_000, original: false, stream: null },
  })));
  await act(async () => {
    oldStart.resolve();
    oldStatus.resolve(state(1_125_000));
    c.cacheEvents.onmessage([{ assetId: "a", stream: 0, source: { start: 48_000, end: 72_000 } }]);
    a.cacheEvents.onmessage([{ assetId: "a", stream: 0, source: { start: 0, end: 24_000 } }]);
  });
  expect(calls("wave_play_status")).toEqual([{ id: a.id }, { id: c.id }]);
  expect(calls("wave_play_stop")).toEqual([]);
  expect(editor.sourceTrack.position).toBe(3.25);
  expect(editor.sourceTrack.playing).toBe(true);
  expect(editor.sourceTrack.cache?.active).toEqual([{ start: 1, end: 1.5 }]);
});

it.each([false, true])("不用旧的停止回包覆盖新定位，需要时保留消费位置（另有跳播：%s）", async move => {
  setupPlayback();
  const stopping = late<ReturnType<typeof state>>();
  reply.wave_play_stop = () => stopping.promise;
  reply.wave_play_status = () => state(1_400_000);
  await open();
  await act(async () => editor.sourceTrack.play(1));
  const id = starts()[0].id;
  await act(async () => editor.sourceTrack.play());
  expect(editor.sourceTrack.playing).toBe(false);
  expect(calls("wave_play_stop")).toEqual([{ id }]);
  if (move) await act(async () => editor.sourceTrack.seek(4));
  await act(async () => stopping.resolve(state(1_600_000, "stopped")));
  expect(editor.sourceTrack.position).toBe(move ? 4 : 1.6);
});

it("换素材与换工程会停止原请求，迟到的状态和缓存不会恢复旧播放", async () => {
  setupPlayback([playbackAsset("a"), playbackAsset("b")]);
  const old = late<ReturnType<typeof state>>();
  const next = late<ReturnType<typeof state>>();
  reply.wave_play_status = () => calls("wave_play_status").length === 1 ? old.promise : next.promise;
  await open();
  await act(async () => editor.sourceTrack.play(1));
  const first = starts()[0];
  await act(async () => editor.sourceLibrary.choose("b"));
  expect(editor.sourceTrack.position).toBe(0);
  await act(async () => editor.sourceTrack.play(2));
  const second = starts()[1];
  await open("B");
  await act(async () => {
    first.cacheEvents.onmessage([{ assetId: "a", stream: 0, source: { start: 0, end: 24_000 } }]);
    old.resolve(state(1_250_000));
    next.resolve(state(2_250_000));
  });
  expect(calls("wave_play_stop")).toEqual([{ id: first.id }, { id: second.id }]);
  expect(editor.sourceTrack.position).toBe(0);
  expect(editor.sourceTrack.playing).toBe(false);
  expect(editor.sourceTrack.cache?.active).toEqual([]);
});

it("版本冲突最多自动重试两次，用户点重试时复用目标但分配新 ID", async () => {
  setupPlayback();
  reply.wave_play_start = () => {
    if (starts().length <= 3) throw { code: "VERSION_CONFLICT", message: "合成版本冲突" };
  };
  reply.wave_play_status = () => state(2_300_000);
  await open();
  reply.timeline_document = () => playbackDocument(Math.min(3, starts().length + 1));
  await act(async () => editor.sourceTrack.play(2));
  expect(starts().map(({ request }) => request.revision)).toEqual([1, 2, 3]);
  expect(starts().map(({ request }) => request.startUs)).toEqual([2_000_000, 2_000_000, 2_000_000]);
  expect(editor.sourceTrack.error).toBe("合成版本冲突");
  expect(editor.sourceTrack.retryPlayback).toBeTypeOf("function");
  await act(async () => editor.sourceTrack.retryPlayback?.());
  expect(starts().map(({ request }) => request.revision)).toEqual([1, 2, 3, 3]);
  expect(new Set(starts().map(({ id }) => id)).size).toBe(4);
  expect(editor.sourceTrack.error).toBe("");
  expect(editor.sourceTrack.position).toBe(2.3);
  expect(editor.sourceTrack.retryPlayback).toBeUndefined();
});

it("主序列切换版本按源时间换算，准备中保留旧位置直到切换播放", async () => {
  setupPlayback();
  reply.wave_play_status = () => {
    if (starts().length === 1) return state(4_000_000);
    return calls("wave_play_status").length === 2 ? state(3_000_000, "preparing") : state(3_200_000, "playing", 1);
  };
  await open();
  await act(async () => editor.sourceTrack.play(3));
  expect(editor.sourceTrack.position).toBe(4);
  reply.timeline_document = () => playbackDocument(2, 2, 48_000);
  await act(async () => saved(event(2)));
  expect(starts().map(({ request }) => request.startUs)).toEqual([3_000_000, 3_000_000]);
  expect(starts()[1].request.audioRevision).toBe(2);
  expect(editor.sourceTrack.position).toBe(4);
  expect(editor.sourceTrack.preparing).toBe(true);
  expect(editor.sourceTrack.auditionVersion).toEqual({ playing: 1, current: 2 });
  await act(async () => { await vi.advanceTimersByTimeAsync(100); });
  expect(editor.sourceTrack.position).toBe(3.2);
  expect(editor.sourceTrack.playing).toBe(true);
  expect(editor.sourceTrack.auditionVersion).toBeUndefined();
  expect(speechPlayback.protect).toHaveBeenCalled();
});

it("配对来源版本冲突按原音轨重试，继续沿用源位置", async () => {
  setupPlayback();
  reply.wave_play_start = () => {
    if (starts().length === 1) throw { code: "VERSION_CONFLICT" };
  };
  reply.wave_info = () => ({ revision: 3, audioRevision: 7 });
  reply.wave_play_status = () => state(1_250_000);
  await open("A", {
    stream: 1, media: { name: "合成", buffer: {} as AudioBuffer, workspace: makeImportedWorkspace(10, []) },
    edit: () => undefined, save: () => {}, error: "", saveStatus: "",
  });
  await act(async () => editor.trackControl?.playSource?.(1));
  expect(calls("wave_info")).toEqual([{ path: "A", assetId: "a" }]);
  expect(starts().map(({ assetId, request }) => ({ assetId, request }))).toEqual([
    { assetId: "a", request: { revision: 1, audioRevision: 1, startUs: 1_000_000, original: true, stream: 1 } },
    { assetId: "a", request: { revision: 3, audioRevision: 7, startUs: 1_000_000, original: true, stream: 1 } },
  ]);
  expect(editor.trackControl?.originalPosition).toBe(1.25);
});


it("正在检查缓存时合并播放通知，只补查一次；定时 tick 不把旧查询排成长队", async () => {
  setupPlayback();
  const first = late<{ ready: { start: number; end: number }[] }>();
  const trailing = late<{ ready: { start: number; end: number }[] }>();
  reply.wave_cache_read = () => calls("wave_cache_read").length === 1 ? first.promise : trailing.promise;
  reply.wave_play_status = () => state(2_000_000);
  await open();
  await act(async () => editor.sourceTrack.play(2));
  const { cacheEvents } = starts()[0];
  await act(async () => {
    cacheEvents.onmessage([{ assetId: "a", stream: 0, source: { start: 96_000, end: 120_000 } }]);
    cacheEvents.onmessage([{ assetId: "a", stream: 0, source: { start: 120_000, end: 144_000 } }]);
    await vi.advanceTimersByTimeAsync(1400);
  });
  expect(calls("wave_cache_read")).toHaveLength(1);
  expect(editor.sourceTrack.cache).toEqual({ ready: [], active: [{ start: 2.5, end: 3 }] });
  await act(async () => first.resolve({ ready: [{ start: 0, end: 48_000 }] }));
  expect(calls("wave_cache_read")).toHaveLength(2);
  expect(editor.sourceTrack.cache?.ready).toEqual([{ start: 0, end: 1 }]);
  await act(async () => trailing.resolve({ ready: [{ start: 0, end: 72_000 }] }));
  expect(calls("wave_cache_read")).toHaveLength(2);
  expect(editor.sourceTrack.cache?.ready).toEqual([{ start: 0, end: 1.5 }]);
});

it("音频版本更新后丢弃旧绿线回包，原生参数跟随新版本", async () => {
  setupPlayback();
  const first = late<{ ready: { start: number; end: number }[] }>();
  reply.wave_cache_read = () => calls("wave_cache_read").length === 1 ? first.promise : { ready: [{ start: 48_000, end: 96_000 }] };
  await open();
  reply.timeline_document = () => playbackDocument(2, 2);
  await act(async () => saved(event(2)));
  expect(editor.sourceTrack.cache?.ready).toEqual([{ start: 1, end: 2 }]);
  await act(async () => first.resolve({ ready: [{ start: 0, end: 12_000 }] }));
  expect(editor.sourceTrack.cache?.ready).toEqual([{ start: 1, end: 2 }]);
  expect(calls("wave_cache_read")).toEqual([1, 2].map(audioRevision => ({
    path: "A", assetId: null, audioRevision, stream: null, original: false,
  })));
});

it("缓存检测暂时失败保留已确认绿线，下一轮重新读取", async () => {
  setupPlayback();
  reply.wave_cache_read = () => {
    const count = calls("wave_cache_read").length;
    if (count === 2) throw new Error("合成缓存读取错误");
    return { ready: [{ start: 0, end: (count === 1 ? 1 : 2) * 48_000 }] };
  };
  await open();
  expect(editor.sourceTrack.cache?.ready).toEqual([{ start: 0, end: 1 }]);
  await act(async () => { await vi.advanceTimersByTimeAsync(699); });
  expect(calls("wave_cache_read")).toHaveLength(1);
  await act(async () => { await vi.advanceTimersByTimeAsync(1); });
  expect(calls("wave_cache_read")).toHaveLength(2);
  expect(editor.sourceTrack.cache?.ready).toEqual([{ start: 0, end: 1 }]);
  await act(async () => { await vi.advanceTimersByTimeAsync(700); });
  expect(calls("wave_cache_read")).toHaveLength(3);
  expect(editor.sourceTrack.cache?.ready).toEqual([{ start: 0, end: 2 }]);
});

type WaveformCall = { path: string; session: number; tracks: [string, number[]][];
  events: { onmessage(value: [string, number, number[]]): void } };
const waveforms = () => calls("multitrack_waveform") as WaveformCall[];
const tallestPeak = (id: string) => Math.max(0, ...(editor.sequenceTimeline.rows.find(row => row.id === id)?.peaks ?? []));

it("素材轮询一次只允许一个未完成的请求，保留列表身份，空回包可清除读取错误", async () => {
  setupPlayback();
  const pending = late<{ change: number; revision: number; intents: []; assets: MediaAsset[] }>();
  const items = [playbackAsset("a")];
  reply.multitrack_assets = () => {
    switch (calls("multitrack_assets").length) {
      case 1: return pending.promise;
      case 2: return { change: 1, revision: 1, intents: [], assets: [playbackAsset("a")] };
      case 3: throw new Error("素材暂不可用");
      default: return null;
    }
  };
  await open();
  await act(async () => { await vi.advanceTimersByTimeAsync(2100); });
  expect(calls("multitrack_assets")).toEqual([{ path: "A", known: -1 }]);
  await act(async () => pending.resolve({ change: 1, revision: 1, intents: [], assets: items }));
  expect(editor.sourceLibrary.assets).toBe(items);
  await act(async () => { await vi.advanceTimersByTimeAsync(700); });
  expect(editor.sourceLibrary.assets).toBe(items);
  await act(async () => { await vi.advanceTimersByTimeAsync(700); });
  expect(editor.projectError).toBe("素材暂不可用");
  expect(editor.sourceLibrary.assets).toBe(items);
  await act(async () => { await vi.advanceTimersByTimeAsync(700); });
  expect(editor.projectError).toBeUndefined();
  expect(calls("multitrack_assets")).toEqual([{ path: "A", known: -1 }, ...Array(3).fill({ path: "A", known: 1 })]);
});

it("切换有独立身份的工程，旧素材回包和旧波形事件不会更新新工程", async () => {
  // AppShell uses the selected path as the editor's key. Use that same lifecycle.
  setupPlayback();
  const assetBefore = [playbackAsset("a")];
  const oldAssets = late<{ change: number; revision: number; intents: []; assets: MediaAsset[] }>();
  const oldWave = late<void>();
  const newWave = late<void>();
  reply.multitrack_assets = () => {
    if (calls("multitrack_assets").length === 1) return { change: 1, revision: 1, intents: [], assets: assetBefore };
    if (calls("multitrack_assets").length === 2) return oldAssets.promise;
    return { change: 1, revision: 1, intents: [], assets: [{ ...playbackAsset("a"), path: "new.wav" }] };
  };
  reply.multitrack_waveform = () => waveforms().length === 1 ? oldWave.promise : newWave.promise;
  await open("A", undefined, "A");
  await act(async () => { await vi.advanceTimersByTimeAsync(700); });
  await open("B", undefined, "B");
  const [old, current] = waveforms();
  expect([old.path, current.path]).toEqual(["A", "B"]);
  expect(calls("multitrack_assets").slice(0, 3)).toEqual([{ path: "A", known: -1 }, { path: "A", known: 1 }, { path: "B", known: -1 }]);
  await act(async () => {
    current.events.onmessage(["a", 0, [0.25]]);
    old.events.onmessage(["a", 0, [0.9]]);
    oldWave.resolve();
    oldAssets.resolve({ change: 99, revision: 99, intents: [], assets: assetBefore });
  });
  expect(editor.sourceLibrary.assets[0].path).toBe("new.wav");
  expect(tallestPeak("a:0")).toBe(0.25);
  expect(editor.waveformLoading).toBe(true);
  await act(async () => newWave.resolve());
  expect(editor.waveformLoading).toBe(false);
});

it("只准备主序列所用素材的波形，保留已有流，忽略上一组的迟到事件", async () => {
  setupPlayback([playbackAsset("a"), playbackAsset("b")]);
  const oldWave = late<void>();
  const newWave = late<void>();
  reply.multitrack_waveform = () => waveforms().length === 1 ? oldWave.promise : newWave.promise;
  await open();
  expect(waveforms().map(({ path, session, tracks }) => ({ path, session, tracks })))
    .toEqual([{ path: "A", session: 1, tracks: [["a", [0, 1]]] }]);
  await act(async () => waveforms()[0].events.onmessage(["a", 0, [0.25]]));
  const doc = playbackDocument(2);
  doc.timeline.clips = [...doc.timeline.clips, { ...doc.timeline.clips[0], id: "b-clip", sourceId: "b", stream: 1 }];
  reply.timeline_document = () => doc;
  await act(async () => saved(event(2)));
  expect(waveforms()[1].tracks).toEqual([["a", [1]], ["b", [0, 1]]]);
  await act(async () => {
    waveforms()[0].events.onmessage(["a", 1, [0.95]]);
    oldWave.resolve();
  });
  expect(tallestPeak("a:0")).toBe(0.25);
  expect(tallestPeak("a:1")).toBe(0);
  expect(editor.waveformLoading).toBe(true);
  await act(async () => {
    waveforms()[1].events.onmessage(["a", 1, [0.5]]);
    waveforms()[1].events.onmessage(["b", 1, [0.75]]);
    newWave.resolve();
  });
  expect(tallestPeak("a:1")).toBe(0.5);
  expect(tallestPeak("b:1")).toBe(0.75);
  expect(editor.waveformLoading).toBe(false);
});

it("波形失败结束装载状态，不阻断文稿、原生播放或下一次转写更新", async () => {
  setupPlayback();
  reply.timeline_document = () => ({ ...playbackDocument(), words: snapshot(1, "先有文稿").words });
  reply.multitrack_waveform = () => { throw new Error("波形测试失败"); };
  reply.wave_play_status = () => state(1_400_000);
  await open();
  expect(waveforms()).toHaveLength(1);
  expect(editor.waveformLoading).toBe(false);
  expect(editor.sequenceTimeline.words[0].text).toBe("先有文稿");
  await act(async () => editor.sourceTrack.play(1));
  expect(editor.sourceTrack.playing).toBe(true);
  reply.timeline_document = () => ({ ...playbackDocument(2), words: snapshot(2, "继续更新").words });
  await act(async () => saved(event(2)));
  expect(editor.sequenceTimeline.words[0].text).toBe("继续更新");
  expect(editor.projectError).toBeUndefined();
});

it("源音试听走有界原声请求，原样接收两种字节回包，更换试听时立即释放旧 URL", async () => {
  const asset = playbackAsset("a");
  asset.media.durationUs = 90_000_000;
  setupPlayback([asset]);
  const create = vi.spyOn(URL, "createObjectURL").mockReturnValueOnce("blob:synthetic-first").mockReturnValueOnce("blob:synthetic-review");
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  reply.multitrack_preview = () => calls("multitrack_preview").length === 1 ? [1, 2, 255] : Uint8Array.from([3, 4]).buffer;
  await open();
  await act(async () => editor.sourceLibrary.preview(asset, 0));
  expect(editor.sourceLibrary.audition).toEqual({ assetId: "a", stream: 0, issue: false, url: "blob:synthetic-first" });
  const filter = { assetId: "a", stream: 1, stage: "align", state: "review" } as const;
  await act(async () => editor.sourceLibrary.speechIssues.listen(filter, { startUs: 2_000_000, endUs: 46_000_000 }));
  expect(calls("multitrack_preview")).toEqual([
    { path: "A", assetId: "a", stream: 0, startUs: 0, endUs: 12_000_000, review: false },
    { path: "A", assetId: "a", stream: 1, startUs: 2_000_000, endUs: 22_000_000, review: true },
  ]);
  expect(editor.sourceLibrary.audition).toBeUndefined();
  expect(editor.sourceLibrary.speechIssues.audition?.url).toBe("blob:synthetic-review");
  const blobs = create.mock.calls.map(([blob]) => {
    if (!(blob instanceof Blob)) throw new Error("试听 URL 不是由音频 Blob 创建");
    return blob;
  });
  expect(blobs.map(blob => blob.type)).toEqual(["audio/wav", "audio/wav"]);
  expect(await Promise.all(blobs.map(async blob => Array.from(new Uint8Array(await blob.arrayBuffer())))))
    .toEqual([[1, 2, 255], [3, 4]]);
  expect(revoke.mock.calls).toEqual([["blob:synthetic-first"]]);
  await act(async () => editor.sourceLibrary.speechIssues.stopListening!());
  expect(editor.sourceLibrary.speechIssues.audition).toBeUndefined();
  expect(revoke.mock.calls).toEqual([["blob:synthetic-first"], ["blob:synthetic-review"]]);
});

it("先后点击两个源音片段，迟到字节不分配 URL；退出原工程释放当前 URL", async () => {
  const asset = playbackAsset("a");
  setupPlayback([asset]);
  const create = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:last-source");
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  const lateBytes = late<number[]>();
  reply.multitrack_preview = () => calls("multitrack_preview").length === 1 ? lateBytes.promise : [2];
  await open("A", undefined, "A");
  await act(async () => editor.sourceLibrary.preview(asset, 0));
  await act(async () => editor.sourceLibrary.preview(asset, 1));
  await act(async () => lateBytes.resolve([1]));
  expect(editor.sourceLibrary.audition?.stream).toBe(1);
  expect(create).toHaveBeenCalledTimes(1);
  expect(revoke).not.toHaveBeenCalled();
  await open("B", undefined, "B");
  expect(editor.sourceLibrary.audition).toBeUndefined();
  expect(revoke.mock.calls).toEqual([["blob:last-source"]]);
});

it("源音复核先校验范围，读取失败只记试听错误并能重试", async () => {
  const asset = playbackAsset("a");
  setupPlayback([asset]);
  const create = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:source-retry");
  vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  reply.multitrack_preview = () => {
    if (calls("multitrack_preview").length === 1) throw new Error("源音暂不可读");
    return [8];
  };
  await open();
  const filter = { assetId: "a", stream: 0, stage: "align", state: "review" } as const;
  await act(async () => editor.sourceLibrary.speechIssues.listen(filter, { startUs: 10_000_000, endUs: 11_000_000 }));
  expect(calls("multitrack_preview")).toEqual([]);
  expect(editor.sourceLibrary.speechIssues.audition?.error).toBe("这个时间范围没有可试听的源音频。");
  const target = { startUs: 8_000_000, endUs: 11_000_000 };
  await act(async () => editor.sourceLibrary.speechIssues.listen(filter, target));
  expect(editor.sourceLibrary.speechIssues.audition?.error).toBe("源音暂不可读");
  expect(editor.projectError).toBeUndefined();
  expect(create).not.toHaveBeenCalled();
  await act(async () => editor.sourceLibrary.speechIssues.listen(filter, target));
  expect(calls("multitrack_preview")).toEqual(Array(2).fill({
    path: "A", assetId: "a", stream: 0, startUs: 8_000_000, endUs: 10_000_000, review: true,
  }));
  expect(editor.sourceLibrary.speechIssues.audition?.url).toBe("blob:source-retry");
});

it("追加素材通过导入面板交给工程，失败保留现有文稿，成功读到新版本后才关闭面板", async () => {
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  await open();
  const before = editor.sequenceTimeline.words;
  const items = [{ input: "/synthetic/interview.wav", subtitle: "/synthetic/cue.srt", stream: 1 }];
  reply.project_ingest = () => { throw new Error("素材不存在"); };
  await act(async () => editor.sourceLibrary.add());
  expect(importSheet?.append).toBe(true);
  await act(async () => {
    await expect(importSheet!.onSubmit!("ignored", items, false)).rejects.toThrow("素材不存在");
  });
  expect(editor.waveActions.revision).toBe(1);
  expect(editor.sequenceTimeline.words).toBe(before);
  expect(calls("timeline_document")).toEqual([{ path: "A" }]);
  expect(importSheet).toBeDefined();
  const writing = late<void>();
  reply.project_ingest = () => writing.promise;
  let job: Promise<void> | undefined;
  await act(async () => { job = importSheet?.onSubmit?.("ignored", items, true); });
  expect(importSheet).toBeDefined();
  expect(editor.waveActions.revision).toBe(1);
  await act(async () => {
    reply.timeline_document = () => snapshot(2, "新素材");
    writing.resolve();
    await job;
  });
  expect(calls("project_ingest")).toEqual([{ path: "A", items, append: false }, { path: "A", items, append: true }]);
  expect(importSheet).toBeUndefined();
  expect(editor.waveActions.revision).toBe(2);
  expect(editor.sequenceTimeline.words[0].text).toBe("新素材");
  expect(speechPlayback.control).not.toHaveBeenCalled();
});

it("轨道字幕导入保留选择的流，取消不写入，成功读回版本才入队", async () => {
  const asset = playbackAsset("a");
  setupPlayback([asset]);
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  await open();
  reply["plugin:dialog|open"] = () => null;
  await act(async () => editor.sourceLibrary.importSubtitle?.(asset, 1));
  expect(calls("multitrack_import_srt")).toEqual([]);
  reply["plugin:dialog|open"] = () => "/synthetic/cue.srt";
  const writing = late<MediaAsset>();
  reply.multitrack_import_srt = () => writing.promise;
  await act(async () => editor.sourceLibrary.importSubtitle?.(asset, 1));
  expect(calls("plugin:dialog|open")).toEqual(Array(2).fill({ options: { filters: [{ name: "SRT 字幕", extensions: ["srt"] }] } }));
  expect(calls("multitrack_import_srt")).toEqual([{ path: "A", assetId: "a", stream: 1, input: "/synthetic/cue.srt" }]);
  expect(speechPlayback.control).not.toHaveBeenCalled();
  const updated = { ...asset, alignedStreams: [1] };
  speechPlayback.control.mockImplementation(async () => {
    expect(calls("timeline_document").length).toBeGreaterThan(1);
  });
  await act(async () => {
    reply.timeline_document = () => ({ ...playbackDocument(2), words: snapshot(2, "新字幕").words });
    writing.resolve(updated);
  });
  expect(editor.waveActions.revision).toBe(2);
  expect(editor.sourceLibrary.assets).toEqual([updated]);
  expect(speechPlayback.control).toHaveBeenCalledExactlyOnceWith({ assetId: "a", stream: 1 }, "enqueue");
});

it("时间线旧版本被拒绝时仍展示原稿，不重试而成功提交后显示原生读回的新版本", async () => {
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  await open();
  const before = editor.sequenceTimeline.words;
  reply.timeline_edit = () => { throw { code: "VERSION_CONFLICT", message: "工程版本已变化" }; };
  await act(async () => editor.sequenceTimeline.insert("asset-2", 200, 1));
  expect(calls("timeline_edit")).toEqual([{ path: "A", revision: 1, command: { op: "insert_asset", assetId: "asset-2", atFrame: 100, stream: 1 } }]);
  expect(editor.waveActions.revision).toBe(1);
  expect(editor.sequenceTimeline.words).toBe(before);
  expect(calls("timeline_document")).toEqual([{ path: "A" }]);
  reply.timeline_edit = () => ({ revision: 2 });
  reply.timeline_document = () => snapshot(2, "保存的新稿");
  await act(async () => editor.sequenceTimeline.insert("asset-2", 5));
  expect(calls("timeline_edit")[1]).toEqual({ path: "A", revision: 1, command: { op: "insert_asset", assetId: "asset-2", atFrame: 5, stream: undefined } });
  expect(editor.waveActions.revision).toBe(2);
  expect(editor.sequenceTimeline.words[0].text).toBe("保存的新稿");
});

it("内容标记只对 PROJECT_BUSY 在同一版本上重试一次，不提前读取新文稿", async () => {
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  await open();
  reply.timeline_edit = () => {
    if (calls("timeline_edit").length === 1) throw { code: "PROJECT_BUSY" };
    return { revision: 2 };
  };
  const mark: Mark = { id: "test-mark", type: "highlight", origin: "user", note: "测试", anchor: { scope: "sequence", ids: ["w"] } };
  let saving: Promise<void> | undefined;
  await act(async () => { saving = editor.onSourceMark?.(mark); });
  expect(calls("timeline_edit")).toEqual([{
    path: "A", revision: 1, command: { op: "add_mark", kind: "highlight", origin: "user", note: "测试",
      targets: [{ clipId: "c", wordId: "source-word", expectedStartFrame: 0, expectedEndFrame: 100 }] },
  }]);
  expect(calls("timeline_document")).toEqual([{ path: "A" }]);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(249);
    expect(calls("timeline_edit")).toHaveLength(1);
    reply.timeline_document = () => snapshot(2, "标记后的文稿");
    await vi.advanceTimersByTimeAsync(1);
    await saving;
  });
  expect(calls("timeline_edit")).toHaveLength(2);
  expect(calls("timeline_edit")[0]).toBe(calls("timeline_edit")[1]);
  expect(editor.waveActions.revision).toBe(2);
});

const pairedSynthetic = {
  stream: 0, media: { name: "合成", buffer: {} as AudioBuffer, workspace: makeImportedWorkspace(10, []) },
  edit: () => undefined, save: () => {}, error: "", saveStatus: "",
};
const pairedTrack = (id: string) => ({ ...playbackAsset(id), alignedStreams: [0] });
const trackDocument = (id: string): TrackDocument => ({
  words: [{ id: id + "-word", text: "轨道文稿", startUs: 0, endUs: 150000 }], marks: [], outline: [],
});

it("轨道结构请求使用当前工程版本和真实字 ID，失败不自动重试，非法锚点不写入", async () => {
  setupPlayback([pairedTrack("a"), pairedTrack("b")]);
  const original = trackDocument("b");
  reply.multitrack_document = () => original;
  await open("A", pairedSynthetic);
  await act(async () => editor.sourceLibrary.choose("b"));
  expect(calls("multitrack_document").slice(-1)[0]).toEqual({ path: "A", assetId: "b", stream: 0 });
  expect(editor.waveActions).toBeUndefined();
  const structure = { kind: "heading", title: "合成章节", level: 2 } as const;
  await expect(editor.onSourceStructure?.("missing", structure)).rejects.toThrow("重新选择起点");
  expect(calls("multitrack_set_structure")).toHaveLength(0);
  reply.multitrack_set_structure = () => { throw { code: "VERSION_CONFLICT" }; };
  await act(async () => {
    await expect(editor.onSourceStructure?.("track-word-0", structure)).rejects.toMatchObject({ code: "VERSION_CONFLICT" });
  });
  expect(calls("multitrack_set_structure")).toEqual([{
    path: "A", assetId: "b", stream: 0, revision: 1, entry: { ...structure, wordId: "b-word" },
  }]);
  expect(editor.sourceMarks).toEqual([]);
});

it("轨道标记写入源字 ID，切轨后的旧回包不得覆盖新轨", async () => {
  setupPlayback([pairedTrack("a"), pairedTrack("b"), pairedTrack("c")]);
  const b = trackDocument("b");
  const c = trackDocument("c");
  c.marks = [{ id: "c-mark", type: "highlight", origin: "user", anchor: { ids: ["c-word"] } }];
  reply.multitrack_document = () => {
    const args = calls("multitrack_document").slice(-1)[0];
    return args && "assetId" in args && args.assetId === "c" ? c : b;
  };
  await open("A", pairedSynthetic);
  await act(async () => editor.sourceLibrary.choose("b"));
  const pending = late<TrackDocument>();
  reply.multitrack_add_mark = () => pending.promise;
  const mark: Mark = { id: "b-mark", type: "highlight", origin: "user", anchor: { scope: "sequence", ids: ["track-word-0"] } };
  let saving: Promise<void> | undefined;
  await act(async () => { saving = editor.onSourceMark?.(mark); });
  expect(calls("multitrack_add_mark")).toEqual([{ path: "A", assetId: "b", stream: 0, revision: 1,
    mark: { ...mark, anchor: { scope: "source", ids: ["b-word"] } } }]);
  await act(async () => editor.sourceLibrary.choose("c"));
  expect(editor.sourceMarks?.map(item => item.id)).toEqual(["c-mark"]);
  await act(async () => {
    pending.resolve({ ...b, marks: [{ ...mark, anchor: { ids: ["b-word"] } }] });
    await saving;
  });
  expect(editor.sourceMarks?.map(item => item.id)).toEqual(["c-mark"]);
});

it("撤销冲突保持原版本和范围，不请求回执；成功读回后才清除范围", async () => {
  await open();
  await act(async () => editor.waveActions.select({ start: 0, end: 0.001 }));
  const old = editor.sequenceTimeline.words;
  reply.timeline_history = () => { throw { code: "UNDO_CONFLICT", message: "另一项编辑已修改原范围" }; };
  await act(async () => editor.waveActions.undo());
  expect(calls("timeline_history")).toHaveLength(1);
  expect(calls("timeline_operation")).toHaveLength(0);
  expect(editor.waveActions.range).toEqual({ start: 0, end: 0.001 });
  expect(editor.sequenceTimeline.words).toBe(old);
  expect(editor.waveActions.revision).toBe(1);
  reply.timeline_history = () => ({ revision: 2, change: 2 });
  reply.timeline_changes = () => ({ reset: true, changes: [] });
  reply.timeline_document = () => snapshot(2, "撤销后");
  await act(async () => editor.waveActions.undo());
  expect(editor.waveActions.revision).toBe(2);
  expect(editor.waveActions.range).toBeUndefined();
  expect(editor.sequenceTimeline.words[0].text).toBe("撤销后");
});
