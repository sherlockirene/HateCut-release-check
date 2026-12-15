import { beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { createDesktopProject } from "./nativeProjects";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
beforeEach(() => vi.clearAllMocks());

test("选的是父目录，打开后端返回的项目文件", async () => {
  const items = [{ input: "/录音/采访.wav" }];
  vi.mocked(open).mockResolvedValue("/播客工程");
  const output = "/播客工程/第 01 期/第 01 期.podedit";
  vi.mocked(invoke).mockResolvedValue(output);
  expect(await createDesktopProject("第 01 期", items, true)).toBe(output);
  expect(open).toHaveBeenCalledWith({ directory: true, multiple: false, title: "选择项目保存位置" });
  expect(invoke).toHaveBeenCalledWith("project_create_in", {
    folder: "/播客工程", title: "第 01 期", items, append: true,
  });
});

test("仅勾选时传入全量播放缓存，允许先建空项目", async () => {
  vi.mocked(open).mockResolvedValue("/合成目录");
  await createDesktopProject("合成项目", [], false, true);
  expect(invoke).toHaveBeenCalledExactlyOnceWith("project_create_in", {
    folder: "/合成目录", title: "合成项目", items: [], append: false, retainPlayback: true,
  });
});

test.each([false, true])("创建时交付按需缓存上限，全量模式也保留该偏好 (%s)", async (retain) => {
  vi.mocked(open).mockResolvedValue("/合成目录");
  await createDesktopProject("合成项目", [], false, retain, 4096);
  expect(invoke).toHaveBeenCalledExactlyOnceWith("project_create_in", {
    folder: "/合成目录", title: "合成项目", items: [], append: false, cacheBudgetMib: 4096,
    ...(retain ? { retainPlayback: true } : {}),
  });
});

test("取消选择目录不会创建项目", async () => {
  vi.mocked(open).mockResolvedValue(null);
  expect(await createDesktopProject("第 01 期", [], false)).toBeUndefined();
  expect(invoke).not.toHaveBeenCalled();
});

test("预览只读取范围，确认仅回传工程路径和本次令牌", async () => {
  const { previewDesktopDelete, deleteDesktopProject } = await import("./nativeProjects");
  const path = "/合成/访谈 A/访谈 A.podedit";
  const plan = { directory: true, target: "/合成/访谈 A", token: "first" };
  vi.mocked(invoke).mockResolvedValueOnce(plan);
  expect(await previewDesktopDelete(path)).toEqual(plan);
  expect(invoke).toHaveBeenCalledExactlyOnceWith("project_delete_preview", { path });
  await expect(deleteDesktopProject(path, undefined)).rejects.toThrow();
  expect(invoke).toHaveBeenCalledTimes(1);
  await deleteDesktopProject(path, plan.token);
  expect(invoke).toHaveBeenLastCalledWith("project_delete", { path, token: "first" });
});
