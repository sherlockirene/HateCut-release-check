import { expect, test, vi } from "vitest";
import { createSpeechSession } from "./speechSession";
import type { CueIssue } from "./cueAlignment";
import type { SpeechJob } from "./useSpeechJobs";

const job: SpeechJob = { assetId: "a", stream: 0, queued: 0, running: 0, done: 0, failed: 1, cancelled: 0, review: 0 };
const cue: CueIssue = { assetId: "a", stream: 0, cueId: "1", state: "failed" };
const other = { ...cue, stream: 1 };

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function fixture() {
  const io = {
    status: vi.fn(async () => [job]),
    cues: vi.fn(async (): Promise<CueIssue[]> => [cue, other]),
    control: vi.fn(async () => [job]),
    repair: vi.fn(async () => ({ alignment: 1, seams: 0 })),
    retry: vi.fn(async (): Promise<void> => {}),
  };
  const view = { wake: vi.fn(), jobs: vi.fn(), issues: vi.fn(), error: vi.fn(), unblock: vi.fn() };
  return { io, view, session: createSpeechSession(io, view) };
}

test("确认前保留失败记录，确认后旧逐句结果不能覆盖，摘要相同仍主动刷新", async () => {
  const { io, view, session } = fixture();
  await session.refresh();
  const old = deferred<CueIssue[]>();
  io.status.mockResolvedValueOnce([{ ...job, done: 1 }]).mockResolvedValue([{ ...job, done: 1 }]);
  io.cues.mockReturnValueOnce(old.promise).mockResolvedValue([other]);
  const pending = session.refresh();
  await vi.waitFor(() => expect(io.cues).toHaveBeenCalledTimes(2));
  const ack = deferred<void>();
  io.retry.mockReturnValueOnce(ack.promise);
  const action = session.retryCues([cue, cue]);
  expect(view.issues).toHaveBeenLastCalledWith([cue, other]);
  ack.resolve();
  await action;
  expect(io.retry).toHaveBeenCalledWith({ assetId: "a", stream: 0 }, ["1"]);
  expect(view.issues).toHaveBeenLastCalledWith([other]);
  await vi.waitFor(() => expect(io.cues).toHaveBeenCalledTimes(3));
  old.resolve([cue, other]);
  await pending;
  expect(view.issues).toHaveBeenLastCalledWith([other]);
});

test.each([true, false])("旧轮询成功或失败都不会覆盖新状态 %s", async fail => {
  const { io, view, session } = fixture();
  const old = deferred<SpeechJob[]>();
  io.status.mockReturnValueOnce(old.promise);
  const pending = session.refresh();
  await session.repairReview(job);
  await vi.waitFor(() => expect(view.jobs).toHaveBeenCalledWith([job]));
  if (fail) old.reject(new Error("旧错误"));
  else old.resolve([]);
  await pending;
  expect(view.error).not.toHaveBeenCalled();
  expect(view.jobs).toHaveBeenLastCalledWith([job]);
});

test("暂停和继续按提交顺序执行，跳过过时回执", async () => {
  const { io, view, session } = fixture();
  const pause = deferred<SpeechJob[]>();
  io.control.mockReturnValueOnce(pause.promise);
  const first = session.control(job, "pause");
  const second = session.control(job, "resume");
  await session.refresh();
  expect(io.control).toHaveBeenCalledTimes(1);
  expect(io.status).not.toHaveBeenCalled();
  pause.resolve([{ ...job, paused: true }]);
  await Promise.all([first, second]);
  expect(io.control).toHaveBeenNthCalledWith(2, job, "resume");
  expect(view.jobs).not.toHaveBeenCalledWith([{ ...job, paused: true }]);
  expect(io.status).toHaveBeenCalledTimes(1);
});

test("跨轨部分失败保留失败组，读失败后同摘要可恢复，写队列继续工作", async () => {
  const { io, view, session } = fixture();
  await session.refresh();
  io.retry.mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("提交失败"));
  io.cues.mockRejectedValueOnce(new Error("读取失败")).mockResolvedValue([other]);
  await expect(session.retryCues([cue, other])).rejects.toThrow("提交失败");
  expect(view.issues).toHaveBeenLastCalledWith([other]);
  await vi.waitFor(() => expect(io.cues).toHaveBeenCalledTimes(2));
  await session.refresh();
  expect(io.cues).toHaveBeenCalledTimes(3);
  await session.control(job, "resume");
  expect(io.control).toHaveBeenCalledTimes(1);
});

test("退出工程后停止剩余分组和排队操作，忽略在途结果", async () => {
  const { io, view, session } = fixture();
  const ack = deferred<void>();
  io.retry.mockReturnValueOnce(ack.promise);
  const action = session.retryCues([cue, other]);
  const queued = session.control(job, "pause");
  await vi.waitFor(() => expect(io.retry).toHaveBeenCalledTimes(1));
  session.close();
  ack.resolve();
  await Promise.allSettled([action, queued]);
  expect(io.retry).toHaveBeenCalledTimes(1);
  expect(io.control).not.toHaveBeenCalled();
  expect(view.issues).not.toHaveBeenCalled();
  expect(io.status).not.toHaveBeenCalled();
});

test("提交失败不移除原记录，不自动重放写入，刷新失败后下次轮询恢复", async () => {
  const { io, view, session } = fixture();
  await session.refresh();
  io.retry.mockRejectedValueOnce(new Error("未入队"));
  io.status.mockRejectedValueOnce(new Error("暂时无法读取"));
  await expect(session.retryCues([cue])).rejects.toThrow("未入队");
  await vi.waitFor(() => expect(view.error).toHaveBeenCalledTimes(1));
  expect(view.issues).toHaveBeenCalledTimes(1);
  expect(view.issues).toHaveBeenLastCalledWith([cue, other]);
  await session.refresh();
  expect(io.cues).toHaveBeenCalledTimes(2);
  expect(io.retry).toHaveBeenCalledTimes(1);
});

test("重试后新的真实失败仍可显示，不永久屏蔽该句", async () => {
  const { io, view, session } = fixture();
  await session.refresh();
  const fresh = deferred<CueIssue[]>();
  io.cues.mockReturnValueOnce(fresh.promise);
  await session.retryCues([cue]);
  expect(view.issues).toHaveBeenLastCalledWith([other]);
  const failed = { ...cue, reason: "新对齐失败" };
  fresh.resolve([failed, other]);
  await vi.waitFor(() => expect(view.issues).toHaveBeenLastCalledWith([failed, other]));
});

test("单句入队就唤醒暂停轨道的执行者，不等待状态读取或租约", async () => {
  const { io, view, session } = fixture();
  const status = deferred<SpeechJob[]>();
  io.status.mockReturnValueOnce(status.promise);
  await session.retryCues([cue, other]);
  expect(view.wake).toHaveBeenCalledTimes(1);
  status.resolve([]);
});

test("批量重试确认后返回当前音轨的等待状态，不唤醒手动对齐", async () => {
  const { io, view, session } = fixture();
  const waiting = { ...job, paused: true, failed: 0, queued: 1 };
  io.control.mockResolvedValueOnce([waiting]);
  expect(await session.control(job, "retry_failed")).toEqual(waiting);
  expect(view.wake).not.toHaveBeenCalled();
});
