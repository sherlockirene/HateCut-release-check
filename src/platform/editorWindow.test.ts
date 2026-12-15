import { expect, test, vi } from "vitest";
import { PhysicalSize } from "@tauri-apps/api/window";
import { expandEditorWindow, restoreHomeWindow } from "./editorWindow";

const { monitor, window } = vi.hoisted(() => ({
  monitor: vi.fn(),
  window: {
    innerSize: vi.fn(), isFullscreen: vi.fn(), isMaximized: vi.fn(),
    setSize: vi.fn(), center: vi.fn(),
  },
}));

vi.mock("@tauri-apps/api/window", async (importOriginal) => ({
  ...await importOriginal<typeof import("@tauri-apps/api/window")>(),
  currentMonitor: monitor,
  getCurrentWindow: () => window,
}));

test("进入编辑器放大窗口，尺寸受当前显示器可用区域约束", async () => {
  monitor.mockResolvedValue({ scaleFactor: 2, workArea: { size: { width: 2600, height: 1700 } } });
  window.innerSize.mockResolvedValue({ width: 1920, height: 1320 });
  window.isFullscreen.mockResolvedValue(false);
  window.isMaximized.mockResolvedValue(false);
  await expandEditorWindow(() => true);
  expect(window.setSize).toHaveBeenCalledWith(new PhysicalSize(2392, 1564));
  expect(window.center).toHaveBeenCalledOnce();
});

test("跳过较大窗口、全屏、最大化及已经离开的编辑器", async () => {
  vi.clearAllMocks();
  monitor.mockResolvedValue({ scaleFactor: 1, workArea: { size: { width: 1920, height: 1080 } } });
  window.innerSize.mockResolvedValueOnce({ width: 1470, height: 925 }).mockResolvedValue({ width: 960, height: 660 });
  window.isFullscreen.mockResolvedValue(false);
  window.isMaximized.mockResolvedValue(false);
  await expandEditorWindow(() => true);
  await expandEditorWindow(() => false);
  window.isFullscreen.mockResolvedValueOnce(true);
  await expandEditorWindow(() => true);
  window.isMaximized.mockResolvedValueOnce(true);
  await expandEditorWindow(() => true);
  expect(window.setSize).not.toHaveBeenCalled();
  expect(window.center).not.toHaveBeenCalled();
});

test("返回主页时缩回紧凑尺寸并居中", async () => {
  vi.clearAllMocks();
  monitor.mockResolvedValue({ scaleFactor: 2, workArea: { size: { width: 3000, height: 2100 } } });
  window.innerSize.mockResolvedValue({ width: 2880, height: 1800 });
  window.isFullscreen.mockResolvedValue(false);
  window.isMaximized.mockResolvedValue(false);
  await restoreHomeWindow(() => true);
  expect(window.setSize).toHaveBeenCalledWith(new PhysicalSize(1920, 1320));
  expect(window.center).toHaveBeenCalledOnce();
});
