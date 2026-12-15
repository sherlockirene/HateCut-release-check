import { act, isValidElement, type ComponentProps, type ReactNode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import SharedSourceEditor from "../features/editor/SharedSourceEditor";
import type App from "../features/editor/App";
import type LiveReview from "../features/editor/sessions/LiveReview";
import { mountPanelFixture } from "./nativePanelFixture";
import type { MainSequenceDocument } from "../shared/mainSequence";

const fixture = vi.hoisted(() => ({
  ipc: vi.fn(), save: vi.fn(), editor: undefined as ComponentProps<typeof App> | undefined,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: fixture.ipc, Channel: class {} }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: fixture.save, open: vi.fn() }));
vi.mock("../features/editor/App", () => ({
  default: (props: ComponentProps<typeof App>) => { fixture.editor = props; return null; },
}));
vi.mock("../features/editor/sessions/ProjectOpening", () => ({ default: () => null }));
vi.mock("../features/editor/activity/ProjectCliActivity", () => ({ ProjectCliActivity: ({ children }: { children: ReactNode }) => children }));
vi.mock("../features/editor/useRetainedPlayback", () => ({ useRetainedPlayback: () => undefined }));
vi.mock("../features/editor/sessions/useProjectExit", () => ({ useProjectAudio: () => ({ key: 1 }), useProjectExit: () => ({}) }));
vi.mock("../features/manuscript/speech/useSpeechJobs", () => ({
  useSpeechJobs: () => ({ jobs: [], active: [], issues: [], protectPlayback: vi.fn(), focus: vi.fn() }),
}));

const original: MainSequenceDocument = { sequenceId: "main", revision: 7, change: 9, audioRevision: 2,
  canUndo: true, canRedo: false, timeline: { sampleRate: 48000, sampleCount: 48000, clips: [] }, words: [] };
const proposals = [{ id: 41, baseRevision: 7, title: "合成意向", status: "pending", operations: [] }];
const detail = { revision: 7, current: "例句", candidate: "修订", startUs: 12, endUs: 48000, canChange: true };
const page = { items: [], total: 51, nextOffset: 40 };
let panel: ReturnType<typeof mountPanelFixture>;
let documentReply: MainSequenceDocument;
let bridge: (name: string) => void;
const calls = (cmd: string) => fixture.ipc.mock.calls.filter(([name]) => name === cmd).map(([, args]) => args);
beforeEach(() => {
  fixture.save.mockReset();
  fixture.ipc.mockReset();
  fixture.editor = undefined;
  documentReply = original;
  bridge = () => {};
  panel = mountPanelFixture();
  fixture.ipc.mockImplementation(async (name: string, args) => {
    switch (name) {
      case "timeline_document": return documentReply;
      case "timeline_changes": return { reset: true, changes: [] };
      case "multitrack_assets": return { revision: 7, change: 9, assets: [], intents: proposals };
      case "wave_cache_read": return { ready: [] };
      case "speech_action":
        if (args.action.op === "issues") return page;
        if (args.action.op === "review_detail") return detail;
        if (args.action.op === "resolve_review") return;
        throw new Error("unexpected speech action");
      case "timeline_export": case "copy_codex_handoff": case "live_action":
        return bridge(name);
      default: throw new Error("unexpected native call " + name);
    }
  });
});
afterEach(async () => { await panel.unmount(); vi.unstubAllGlobals(); });
async function open() {
  await panel.render(<SharedSourceEditor path="synthetic" onHome={() => {}} />);
  if (!fixture.editor) throw new Error("Editor not mounted");
  return fixture.editor;
}

it("导出取消不写盘，失败保留当前版本，重试仍使用原有格式和版本", async () => {
  await open();
  fixture.save.mockResolvedValueOnce(null);
  await act(async () => fixture.editor?.waveActions?.export());
  expect(calls("timeline_export")).toHaveLength(0);
  fixture.save.mockResolvedValue("/synthetic/export.wav");
  bridge = name => { if (name === "timeline_export") throw new Error("合成导出失败"); };
  await act(async () => fixture.editor?.waveActions?.export());
  expect(fixture.editor?.sourceTrack?.error).toBe("合成导出失败");
  expect(fixture.editor?.waveActions?.revision).toBe(7);
  bridge = () => {};
  await act(async () => fixture.editor?.waveActions?.export());
  expect(fixture.save).toHaveBeenCalledWith({ defaultPath: "主序列.wav", filters: [{ name: "WAV", extensions: ["wav"] }] });
  expect(calls("timeline_export")).toEqual(Array(2).fill({ path: "synthetic", revision: 7, output: "/synthetic/export.wav" }));
  expect(calls("wave_edit").length + calls("wave_export").length + calls("wave_info").length).toBe(0);
  expect(calls("project_test_timing")).toHaveLength(0);
});

it("人工复核分页与定位精确，保留原文不刷新，接受结果后才读回新版本", async () => {
  const editor = await open();
  const speech = editor.sourceLibrary?.speechIssues;
  if (!speech) throw new Error("Missing speech issue callbacks");
  const filter = { assetId: "asset-1", stream: 0, stage: "align", state: "review" } as const;
  const key = { chunkId: 10, cueId: "synthetic-cue" };
  expect(await speech.load(filter, 20)).toEqual(page);
  expect(await speech.detail?.(key)).toEqual(detail);
  const readsBefore = calls("timeline_changes").length;
  await act(async () => { await speech.resolve?.({ ...key, decision: "keep", revision: 7 }); });
  expect(calls("timeline_changes")).toHaveLength(readsBefore);
  documentReply = { ...original, revision: 8, change: 10 };
  await act(async () => { await speech.resolve?.({ ...key, decision: "accept", revision: 7 }); });
  expect(fixture.editor?.waveActions?.revision).toBe(8);
  expect(calls("speech_action")).toEqual([
    { path: "synthetic", action: { op: "issues", ...filter, offset: 20, limit: 20 } },
    { path: "synthetic", action: { op: "review_detail", ...key } },
    ...["keep", "accept"].map(decision => ({
      path: "synthetic", action: { op: "resolve_review", request: { ...key, decision, revision: 7 } },
    })),
  ]);
});

it("编辑器交接失败不冒充成功；兼容的意向批准仍使用同一个工程身份", async () => {
  const editor = await open();
  bridge = name => { if (name === "copy_codex_handoff") throw new Error("合成交接失败"); };
  await expect(editor.onCopyCodex?.()).rejects.toThrow("合成交接失败");
  expect(calls("copy_codex_handoff")).toEqual([{ path: "synthetic" }]);
  const pending = editor.review;
  if (!isValidElement<ComponentProps<typeof LiveReview>>(pending)) throw new Error("Missing proposal review");
  await act(async () => pending.props.onApprove(41));
  expect(calls("live_action")).toEqual([{ path: "synthetic", request: { op: "approve", id: 41 } }]);
});
