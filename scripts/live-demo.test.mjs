import { expect, test, vi } from "vitest";
import { preview } from "./live-demo.mjs";

const offline = { ok: false, error: { code: "LIVE_OFFLINE" } };
const ready = { ok: true, result: { ready: true } };
const done = { ok: true, result: { opened: true, speechStarted: true, positionUs: 32_000_000, paused: true } };
function scenario(running, ...answers) {
  const run = vi.fn(() => answers.shift());
  const launch = vi.fn(() => () => true);
  const wait = vi.fn(async check => expect(check()).toBe(true));
  const log = vi.fn();
  return { run, launch, wait, log, running: vi.fn(() => running) };
}

test("复用已就绪的开发窗口，不启动第二个进程", async () => {
  const host = scenario(true, ready, done);
  await preview(host);
  expect(host.running).not.toHaveBeenCalled();
  expect(host.launch).not.toHaveBeenCalled();
  expect(host.run.mock.calls).toEqual([["status"], ["preview"]]);
});

test.each([true, false])("编译等待期间不重启，只有缺少进程才启动：%s", async running => {
  const host = scenario(running, offline, ready, done);
  await preview(host);
  expect(host.launch).toHaveBeenCalledTimes(running ? 0 : 1);
  expect(host.run.mock.calls).toEqual([["status"], ["status"], ["preview"]]);
});

test("拒绝接管或回执不完整时不重试", async () => {
  for (const failure of [{ ok: false, error: { message: "请返回首页" } }, { ok: true, result: { opened: true } }]) {
    const host = scenario(true, ready, failure);
    await expect(preview(host)).rejects.toThrow();
    expect(host.run.mock.calls).toEqual([["status"], ["preview"]]);
    expect(host.launch).not.toHaveBeenCalled();
  }
});
