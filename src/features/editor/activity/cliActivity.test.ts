import { describe, expect, it } from "vitest";
import { activityPollDelay, advanceActivity, initialActivity } from "./cliActivity";
import type { CliActivity } from "../../../platform/cliActivity";

const read = { id: "a", command: "document read", source: "cli", startedAt: 100, status: "running" } satisfies CliActivity;
const exportWav = { ...read, id: "b", command: "timeline export", source: "codex", startedAt: 220 } satisfies CliActivity;

describe("CLI operation feedback", () => {
  it("backs off only between operations and retains fast calls, grace/receipt and demo cadence", () => {
    const idle = initialActivity(10);
    expect(activityPollDelay(idle, false)).toBe(600);
    expect(activityPollDelay(idle, true)).toBe(150);
    const complete = { ...read, status: "complete", finishedAt: 110 } as const;
    const shown = advanceActivity(idle, [complete], 610);
    expect(shown.view.phase).toBe("complete");
    expect(activityPollDelay(shown, false)).toBe(150);
    const receipt = advanceActivity(shown, [complete], 1310);
    expect(activityPollDelay(receipt, false)).toBe(150);
    expect(activityPollDelay(advanceActivity(receipt, [complete], 2410), false)).toBe(600);
    expect(activityPollDelay(advanceActivity(idle, [read], 610), false)).toBe(150);
  });
  it("shows fast calls and keeps the halo through the grace period and next command", () => {
    const complete = { ...read, status: "complete", finishedAt: 110 } as const;
    const start = advanceActivity(initialActivity(90), [complete], 150);
    expect(start.view).toMatchObject({ phase: "complete", active: true, call: complete });
    const next = advanceActivity(start, [complete, exportWav], 240);
    expect(next.view).toMatchObject({ phase: "working", active: true, call: exportWav });
    const end = advanceActivity(next, [complete, { ...exportWav, status: "complete", finishedAt: 300 }], 310);
    expect(advanceActivity(end, [], 1009).view.active).toBe(true);
    const fading = advanceActivity(end, [], 1010);
    expect(fading.view).toMatchObject({ phase: "complete", active: false });
    expect(advanceActivity(fading, [], 2110).view.phase).toBe("idle");
  });

  it("continues while another command is running and keeps a failure for the result", () => {
    const initial = advanceActivity(initialActivity(90), [read, exportWav], 240);
    expect(initial.view.call).toBe(exportWav);
    const failed = { ...exportWav, status: "failed", finishedAt: 250, errorCode: "OUTPUT_EXISTS" } as const;
    const reading = advanceActivity(initial, [read, failed], 260);
    expect(reading.view.call).toBe(read);
    const stopped = advanceActivity(reading, [failed], 270);
    const result = advanceActivity(stopped, [failed], 970);
    expect(result.view).toMatchObject({ phase: "failed", active: false, call: failed });
    expect(advanceActivity(result, [], 10_000).view).toBe(result.view);
  });

  it("resumes live operations when opening the editor and does not replay old results", () => {
    const old = { ...exportWav, status: "complete", finishedAt: 230 } as const;
    expect(advanceActivity(initialActivity(300), [old], 320).view.phase).toBe("idle");
    const started = advanceActivity(initialActivity(300), [read, old], 320);
    expect(started.view.call).toBe(read);
    const stopped = advanceActivity(started, [old], 340);
    expect(stopped.view).toMatchObject({ phase: "stopped", active: true, call: { ...read, status: "stopped" } });
  });
});
