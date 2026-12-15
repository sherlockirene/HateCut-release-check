import { renderToStaticMarkup } from "react-dom/server";
import { invoke } from "@tauri-apps/api/core";
import { expect, test, vi } from "vitest";
import { performanceAction, PerformanceTable, type PerformanceReport } from "./SpeechPerformance";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const report: PerformanceReport = {
  collecting: true, limit: 128,
  rows: [{
    label: "转写", backend: "原生", count: 3, meanMs: 120, p95Ms: 175.5,
    warmMeanMs: 92.25, rtf: 0.015, firstCount: 1,
  }, {
    label: "补标点", backend: "Python", count: 1, meanMs: 12, p95Ms: 12,
    warmMeanMs: null, rtf: null, firstCount: 1,
  }],
};

test("性能明细按阶段展示成功请求、毫秒耗时和实时率，不把无音频的操作标成零", () => {
  const page = renderToStaticMarkup(<PerformanceTable report={report} />);
  for (const value of ["转写", "原生", "Python", "补标点", "120.0", "175.5", "0.015", "P95", "ms", "RTF", "—", "128"]) {
    expect(page).toContain(value);
  }
});

test("没有语音统计时提示如何获取，不显示历史样本", () => {
  const page = renderToStaticMarkup(<PerformanceTable report={{ ...report, rows: [] }} />);
  expect(page).toContain("暂无");
  expect(page).toContain("转写");
  expect(page).not.toContain("175.5");
});

test("只把当前工程与操作交给剪贴板命令，成功后才确认复制和清空", async () => {
  const command = vi.mocked(invoke);
  command.mockResolvedValueOnce(report);
  await expect(performanceAction("private.podedit", "copy")).resolves.toEqual({
    report, feedback: "已复制性能统计",
  });
  expect(command).toHaveBeenLastCalledWith("speech_performance", { path: "private.podedit", action: "copy" });
  command.mockRejectedValueOnce(new Error("剪贴板不可用"));
  await expect(performanceAction("other.podedit", "copy")).rejects.toThrow("剪贴板不可用");
  const empty = { ...report, rows: [] };
  command.mockResolvedValueOnce(empty);
  await expect(performanceAction("other.podedit", "clear")).resolves.toEqual({
    report: empty, feedback: "已清空当前工程统计",
  });
  expect(command).toHaveBeenLastCalledWith("speech_performance", { path: "other.podedit", action: "clear" });
});

test("未开启时只提示首页入口；停止后已有统计继续可读", async () => {
  const disabled = { ...report, collecting: false, rows: [] };
  const view = renderToStaticMarkup(<PerformanceTable report={disabled} />);
  expect(view).toContain("打开或新建项目时采集性能");
  expect(view).not.toContain("175.5");
  const stopped = { ...report, collecting: false };
  vi.mocked(invoke).mockResolvedValueOnce(stopped);
  await expect(performanceAction("show.podedit", "stop")).resolves.toEqual({
    report: stopped, feedback: "已停止采集，保留已有统计",
  });
  expect(renderToStaticMarkup(<PerformanceTable report={stopped} />)).toContain("175.5");
});
