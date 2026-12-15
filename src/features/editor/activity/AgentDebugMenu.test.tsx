import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, test, vi } from "vitest";

afterEach(() => {
  vi.unstubAllEnvs();
  vi.resetModules();
});

test.each([
  { dev: false, flag: undefined, visible: false },
  { dev: false, flag: "0", visible: false },
  { dev: false, flag: "1", visible: true },
  { dev: true, flag: undefined, visible: true },
  { dev: true, flag: "1", visible: true },
])("开发浮窗权限 dev=$dev preview=$flag", async ({ dev, flag, visible }) => {
  vi.stubEnv("DEV", dev);
  vi.stubEnv("VITE_PODCAST_SPEECH_PERF_PREVIEW", flag);
  const { default: AgentDebugMenu, showDebugMenu } = await import("./AgentDebugMenu");
  expect(showDebugMenu).toBe(dev);
  expect((await import("../../../platform/projectPerformance")).performanceAvailable).toBe(visible);
  const html = renderToStaticMarkup(<AgentDebugMenu path="private.podedit" />);
  expect(html.includes("Agent 进度")).toBe(dev);
  expect(html.includes("会话记录")).toBe(dev);
  expect(html.includes("复制路径")).toBe(dev);
  expect(html.includes("开发")).toBe(dev);
  expect(html).not.toContain("性能");
  const { PerformanceDetails } = await import("../../manuscript/speech/SpeechProgress");
  const section = (open: boolean) => renderToStaticMarkup(<PerformanceDetails path="test" visible={open} />);
  expect(section(false)).not.toContain("性能明细");
  expect(section(true).includes("性能明细")).toBe(visible);
  expect(section(true)).not.toContain("本地语音性能");
});
