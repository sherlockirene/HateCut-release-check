import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { LiveDemo, type Instruction } from "./liveDemo";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

function setup() {
  const demo = new LiveDemo();
  const job = { assetId: "asset-1", stream: 0, queued: 3, running: 0, done: 0, failed: 0, cancelled: 0, review: 0, paused: true };
  const view = {
    path: "/temporary/preview.podedit", revision: 2, cursor: 0, duration: 96_000_000, ready: true,
    blocked: false, failed: false, models: true, job,
    control: vi.fn(async () => {}), seek: vi.fn(() => true),
  };
  demo.home = path => {
    if (path) demo.enter(view);
    return "ready";
  };
  function step(action: Instruction["action"], override: Partial<Instruction> = {}) {
    return demo.execute({
      action, ticket: "id-" + action, expiresAt: Date.now() + 20_000, path: view.path, revision: 2,
      positionUs: action === "seek" ? 32_000_000 : null, ...override,
    });
  }
  async function open() {
    expect(await step("check")).toBeNull();
    const opened = step("open");
    await vi.advanceTimersByTimeAsync(710);
    expect(await opened).toBeNull();
  }
  return { demo, view, job, step, open };
}

test("收到 resume、seek 和 pause 不能当作完成，需验证运行、实际播放头与当前段停止", async () => {
  const { demo, step, view, job, open } = setup();
  await open();
  const start = step("start");
  await vi.advanceTimersByTimeAsync(1_000);
  expect(view.control).toHaveBeenCalledWith("resume");
  expect(demo.read()[0].status).toBe("running");
  job.paused = false;
  await vi.advanceTimersByTimeAsync(1_000);
  expect(demo.read()[0].status).toBe("running");
  job.running = 1;
  await vi.advanceTimersByTimeAsync(800);
  expect(await start).toBeNull();
  const seek = step("seek");
  expect(view.seek).toHaveBeenCalledWith(32);
  await vi.advanceTimersByTimeAsync(1_000);
  expect(demo.read()[0].status).toBe("running");
  view.cursor = 32_000_000;
  await vi.advanceTimersByTimeAsync(800);
  expect(await seek).toBeNull();
  const pause = step("pause");
  expect(view.control).toHaveBeenLastCalledWith("pause");
  job.paused = true;
  await vi.advanceTimersByTimeAsync(1_000);
  expect(demo.read()[0].status).toBe("running");
  job.running = 0;
  await vi.advanceTimersByTimeAsync(800);
  expect(await pause).toBeNull();
  expect(demo.read()[0].status).toBe("complete");
});

test("工作中、失效和乱序命令不会打开演示", async () => {
  const { demo, step } = setup();
  demo.home = () => "busy";
  expect(await step("check")).toBe("busy");
  expect(await step("open")).toBe("invalid");
  expect(await step("check", { expiresAt: 0 })).toBe("timeout");
  expect(demo.view).toBeUndefined();
});

test("等待临时项目就绪期间重新确认首页，收到人工操作立即让出", async () => {
  const { demo, step } = setup();
  expect(await step("check")).toBeNull();
  demo.home = () => "busy";
  expect(await step("open")).toBe("busy");
  demo.home = () => "ready";
  expect(await step("check")).toBeNull();
  demo.interrupt();
  expect(await step("open")).toBe("interrupted");
});

test.each(["path", "revision", "models", "blocked"] as const)("拒绝错误项目、版本、缺模型或正在播放：%s", async key => {
  const { step, view, open } = setup();
  await open();
  if (key === "models") view.models = false;
  if (key === "blocked") view.blocked = true;
  const expected = key === "models" ? "models" : key === "blocked" ? "interrupted" : "stale";
  expect(await step("start", key === "path" ? { path: "/unknown" } : key === "revision" ? { revision: 3 } : {})).toBe(expected);
  expect(view.control).not.toHaveBeenCalled();
  expect(view.seek).not.toHaveBeenCalled();
});

test("超时不会在后续操作中重放，失去原窗口时也不确认", async () => {
  const { demo, open, step, job, view } = setup();
  await open();
  const started = step("start");
  await vi.advanceTimersByTimeAsync(20_000);
  expect(await started).toBe("timeout");
  job.running = 1;
  expect(await step("seek")).toBe("invalid");
  expect(view.seek).not.toHaveBeenCalled();
  expect(await demo.execute({ action: "check", path: null, revision: null, positionUs: null, ticket: "x", expiresAt: Date.now() + 1_000 }, -1)).toBe("stale");
});
