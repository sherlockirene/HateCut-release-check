import { afterEach, expect, test, vi } from "vitest";
import { createReviewReader, projectGaps } from "./transcriptionReview";
import type { SpeechIssueAccess } from "./SpeechIssues";

const job = { assetId: "a", stream: 0, kind: "transcribe" as const, queued: 0, running: 0,
  done: 0, cancelled: 0, failed: 1, review: 1 };
const page = (id: number, nextOffset?: number) => ({
  items: [{ id, startUs: id * 1e6, endUs: (id + 1) * 1e6, targets: [] }], total: 1, nextOffset,
});
afterEach(() => { vi.useRealTimers(); });

test("单轨两类问题独立发布，短暂失败自动恢复且无提示", async () => {
  vi.useFakeTimers();
  let calls = 0;
  const reader = createReviewReader(async ({ state }) => {
    if (state === "failed" && !calls++) throw new Error();
    return page(state === "failed" ? 1 : 2);
  }, vi.fn());
  reader.update([job]);
  await vi.advanceTimersByTimeAsync(249);
  expect(reader.snapshot()).toMatchObject({ incomplete: false, gaps: [{ chunkId: 2 }] });
  await vi.advanceTimersByTimeAsync(1);
  expect(reader.snapshot().gaps).toHaveLength(2);
  expect(reader.snapshot().incomplete).toBe(false);
});

test("跨轨后页失败只重读该页，保留上次完整组，恢复后替换", async () => {
  vi.useFakeTimers();
  let failing = false;
  const load = vi.fn<SpeechIssueAccess["load"]>(async ({ stream }, offset) => {
    if (stream) return page(9);
    if (offset && failing) throw new Error();
    return offset ? page(3) : page(failing ? 2 : 1, 1);
  });
  const reader = createReviewReader(load, vi.fn());
  const track = { ...job, review: 0 };
  reader.update([track]);
  await vi.advanceTimersByTimeAsync(0);
  failing = true;
  reader.update([{ ...track, reviewed: 1 }, { ...track, stream: 1 }]);
  await vi.advanceTimersByTimeAsync(1749);
  expect(reader.snapshot().incomplete).toBe(false);
  await vi.advanceTimersByTimeAsync(1);
  expect(reader.snapshot().incomplete).toBe(true);
  expect(reader.snapshot().gaps.map(g => g.chunkId)).toEqual([1, 3, 9]);
  expect(load.mock.calls.map(([, offset]) => offset)).toEqual([0, 1, 0, 0, 1, 1, 1, 1]);
  failing = false;
  reader.retry();
  await vi.advanceTimersByTimeAsync(0);
  expect(reader.snapshot().incomplete).toBe(false);
  expect(load).toHaveBeenCalledTimes(10);
});

test("清零和退出后丢弃迟到的分页结果", async () => {
  vi.useFakeTimers();
  const load = vi.fn(async () => page(2, 1));
  const reader = createReviewReader(load, vi.fn());
  reader.update([job]);
  reader.update([]);
  await vi.advanceTimersByTimeAsync(0);
  expect(reader.snapshot().gaps).toEqual([]);
  reader.update([job]);
  reader.clear();
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(4);
  expect(reader.snapshot().gaps).toEqual([]);
});

test("按成片时间排列空档和接缝，已被正文覆盖的普通缺口不重复显示", () => {
  const gap = { id: "a", chunkId: 1, filter: { ...job, stage: "transcribe" as const, state: "failed" as const },
    target: page(2).items[0], conflict: false };
  const gaps = projectGaps([gap, { ...gap, id: "b", conflict: true }, { ...gap, id: "c", target: page(1).items[0] }],
    (_, target) => target.startUs / 1e6, ["文字"], () => ({ start: 2, end: 3 }), String);
  expect(gaps).toMatchObject([{ id: "c", seam: false, anchor: "文字" }, { id: "b", seam: true, endAnchor: "文字" }]);
});

test("同组新结果先到时旧响应不会覆盖，退出后取消退避中的读取", async () => {
  vi.useFakeTimers();
  let resolveOld!: (result: ReturnType<typeof page>) => void;
  const load = vi.fn<SpeechIssueAccess["load"]>()
    .mockImplementationOnce(() => new Promise(resolve => { resolveOld = resolve; }))
    .mockResolvedValueOnce(page(8))
    .mockRejectedValue(new Error());
  const reader = createReviewReader(load, vi.fn());
  const track = { ...job, failed: 0 };
  reader.update([track]);
  reader.update([{ ...track, reviewed: 1 }]);
  await vi.advanceTimersByTimeAsync(0);
  resolveOld(page(1));
  await vi.advanceTimersByTimeAsync(0);
  expect(reader.snapshot().gaps.map(g => g.chunkId)).toEqual([8]);
  reader.update([{ ...track, reviewed: 2 }]);
  await vi.advanceTimersByTimeAsync(10);
  reader.clear();
  await vi.runAllTimersAsync();
  expect(load).toHaveBeenCalledTimes(3);
});
