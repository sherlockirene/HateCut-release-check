import { expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { copyStartup, Launch } from "./startup";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), isTauri: () => true }));

test("复制只发定长数字和校准，不发送导航 URL、资源或项目内容", async () => {
  vi.stubGlobal("performance", {
    now: () => 75,
    getEntriesByType: () => [{ name: "tauri://localhost/private", responseStart: 0 }],
    getEntriesByName: (name: string) => name === "podcast-document-start"
      ? [{ startTime: 2, detail: "private" }] : [],
  });
  try {
    vi.mocked(invoke).mockResolvedValueOnce(10245);
    await copyStartup();
    expect(invoke).toHaveBeenNthCalledWith(1, "startup_clock");
    expect(invoke).toHaveBeenNthCalledWith(2, "copy_startup", {
      sample: {
        marks: [0, null, 2, null, null, null, null, null, null, null, null, null],
        sync: [75, 10245, 75],
      },
    });
  } finally { vi.unstubAllGlobals(); }
});

test("启动记录只保留第一次有效首页事件，不因 StrictMode 或返回首页重置", () => {
  const launch = new Launch();
  launch.mark(4, -1);
  launch.mark(4, 153);
  launch.mark(4, 1000);
  launch.mark(7, NaN);
  expect(launch.marks).toHaveLength(12);
  expect(launch.marks[4]).toBe(153);
  expect(launch.marks[7]).toBeNull();
  launch.calibrate(5, 8, 4);
  expect(launch.sync).toBeNull();
  launch.calibrate(5, 9, 12);
  launch.calibrate(10, 14, 12);
  launch.calibrate(20, 24, 28);
  expect(launch.sync).toEqual([10, 14, 12]);
});
