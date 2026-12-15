import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { expect, fireEvent, waitFor, within } from "storybook/test";
import { AppearanceProvider } from "../../shared/theme/AppearanceControl";
import ImportPage from "./import/ImportPage";
import ProjectHome from "./ProjectHome";
import "../editor/App.css";

const fixture = { id: "a", name: "访谈 A", updated: 0, cacheBytes: 1536, linked: true };
const recentProjects = [
  { id: "winter", name: "合成演示：第一次启动小车", updated: Date.UTC(2026, 11, 12, 0, 20), cacheBytes: 2 * 1024 ** 3, linked: true },
  { id: "studio", name: "创作谈：第一次录制之后，我们怎样找到自己的声音", updated: Date.UTC(2026, 11, 10, 8, 42), cacheBytes: 46.8 * 1024 ** 2, linked: true },
  { id: "draft", name: "年末节目的剪辑试稿", updated: Date.UTC(2026, 11, 6, 3, 18), cacheBytes: 4.4 * 1024 ** 2 },
];

function Preview({ scene = "confirmation" }: { scene?: "confirmation" | "populated" | "empty" }) {
  const [projects, setProjects] = useState(() => ({
    confirmation: [fixture], populated: recentProjects, empty: [],
  })[scene]);
  const [failedOnce, setFailedOnce] = useState(false);
  const [creating, setCreating] = useState(false);
  const home = <ProjectHome
    creating={creating}
    projects={projects}
    onImport={() => setCreating(true)}
    onPick={scene === "confirmation" ? undefined : async () => {}}
    onConnectCodex={scene === "confirmation" ? undefined : async () => "已连接 Codex。"}
    onOpen={async () => {}}
    onPreviewDelete={async () => ({ directory: true, target: "/合成/访谈 A", token: "preview" })}
    onManage={async (id, action, value) => {
      if (action === "clear") {
        setProjects(current => current.map(project => project.id === id ? { ...project, cacheBytes: 0 } : project));
        return "已释放 1.5 KB";
      }
      if (action !== "delete" || value !== "preview") throw new Error("示例只处理删除项目和清空缓存。");
      if (!failedOnce) {
        setFailedOnce(true);
        throw new Error("暂时无法删除项目。");
      }
      setProjects(current => current.filter(project => project.id !== id));
    }}
  />;
  return scene === "confirmation" ? home : <AppearanceProvider>
    {home}
    {creating && <ImportPage onBack={() => setCreating(false)} onSubmit={async () => {}} />}
  </AppearanceProvider>;
}

const meta = { title: "项目/首页", id: "project-home", component: Preview } satisfies Meta<typeof Preview>;
export default meta;
type Story = StoryObj<typeof meta>;

const RecentProjects: Story = {
  args: { scene: "populated" },
  play: async ({ canvasElement, userEvent }) => {
    const canvas = within(canvasElement);
    const list = canvas.getByRole("list", { name: "最近项目列表" });
    await expect(within(list).getAllByRole("listitem")).toHaveLength(3);
    const menu = within(list).getByRole("button", { name: "合成演示：第一次启动小车 的项目操作" });
    await userEvent.click(menu);
    await expect(canvas.getByRole("button", { name: "在文件管理器显示" })).toBeVisible();
    await userEvent.click(canvas.getByRole("heading", { name: "最近项目" }));
    await expect(menu).toHaveAttribute("aria-expanded", "false");

    await userEvent.click(menu);
    await userEvent.tab();
    await expect(canvas.getByRole("button", { name: "重命名" })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    await expect(menu).toHaveAttribute("aria-expanded", "false");
    await expect(menu).toHaveFocus();

    await userEvent.click(menu);
    const cache = within(list).getByRole("button", { name: "合成演示：第一次启动小车 的缓存 2 GB" });
    await userEvent.click(cache);
    await expect(menu).toHaveAttribute("aria-expanded", "false");
    await expect(cache).toHaveAttribute("aria-expanded", "true");
    await userEvent.click(canvas.getByRole("heading", { name: "最近项目" }));
    await expect(cache).toHaveAttribute("aria-expanded", "false");
  },
};
export const HomeLight: Story = { ...RecentProjects, name: "最近项目 / 浅色", parameters: { themes: { themeOverride: "浅色" } } };
export const HomeDark: Story = { ...RecentProjects, name: "最近项目 / 深色", parameters: { themes: { themeOverride: "深色" } } };
export const EmptyHome: Story = { args: { scene: "empty" }, name: "空项目列表" };

const NewProject: Story = {
  args: { scene: "populated" },
  play: async ({ canvasElement, userEvent }) => {
    const canvas = within(canvasElement);
    const launch = canvas.getByRole("button", { name: "新建项目" });
    await userEvent.click(launch);
    const dialog = within(await canvas.findByRole("dialog", { name: "新建项目" }));
    const input = dialog.getByRole("textbox", { name: "项目名称" });
    const create = dialog.getByRole("button", { name: "创建项目…" });
    await expect(input).toHaveFocus();
    await expect(create).toBeDisabled();
    await expect(dialog.queryByRole("checkbox")).not.toBeInTheDocument();
    await fireEvent.change(input, { target: { value: "新一期节目" } });
    await waitFor(() => expect(create).toBeEnabled());
    await userEvent.click(create); // 模拟取消系统保存位置选择
    await expect(input).toHaveValue("新一期节目");
    await userEvent.click(dialog.getByRole("button", { name: "取消" }));
    await waitFor(() => expect(launch).toHaveFocus());
    await userEvent.click(launch);
    await expect(await canvas.findByRole("textbox", { name: "项目名称" })).toHaveValue("");
  },
};
export const NewProjectLight: Story = { ...NewProject, name: "新建项目 / 浅色", parameters: { themes: { themeOverride: "浅色" } } };
export const NewProjectDark: Story = { ...NewProject, name: "新建项目 / 深色", parameters: { themes: { themeOverride: "深色" } } };

export const DeleteConfirmation: Story = {
  name: "删除项目 · 取消、失败与重试",
  play: async ({ canvasElement, userEvent }) => {
    const canvas = within(canvasElement);
    const screen = within(canvasElement.ownerDocument.body);
    const menu = canvas.getByRole("button", { name: "访谈 A 的项目操作" });
    const openConfirmation = async () => {
      await userEvent.click(menu);
      await userEvent.click(canvas.getByRole("button", { name: "删除项目…" }));
      return screen.findByRole("alertdialog", { name: "将文件夹移到废纸篓？" });
    };

    let dialog = await openConfirmation();
    await expect(dialog).toHaveTextContent("/合成/访谈 A");
    await expect(dialog).toHaveTextContent("文件夹外的素材不受影响");
    await userEvent.click(within(dialog).getByRole("button", { name: "取消" }));
    await waitFor(() => expect(menu).toHaveFocus());
    await expect(canvas.getByRole("button", { name: /^访谈 A$/ })).toBeInTheDocument();

    dialog = await openConfirmation();
    await userEvent.click(within(dialog).getByRole("button", { name: "将文件夹移到废纸篓" }));
    await expect(await within(dialog).findByRole("alert")).toHaveTextContent("暂时无法删除项目。");
    await userEvent.click(within(dialog).getByRole("button", { name: "将文件夹移到废纸篓" }));
    await waitFor(() => expect(canvas.queryByRole("button", { name: /^访谈 A$/ })).not.toBeInTheDocument());
    await waitFor(() => expect(canvas.getByRole("button", { name: "新建项目" })).toHaveFocus());
  },
};

export const ClearCacheConfirmation: Story = {
  name: "清空缓存 · 取消与确认",
  play: async ({ canvasElement, userEvent }) => {
    const canvas = within(canvasElement);
    const screen = within(canvasElement.ownerDocument.body);
    const menu = canvas.getByRole("button", { name: "访谈 A 的缓存 1.5 KB" });
    const openConfirmation = async () => {
      await userEvent.click(menu);
      await userEvent.click(canvas.getByRole("button", { name: /^清空缓存…?$/ }));
      return screen.findByRole("alertdialog", { name: "清空缓存？" });
    };

    let dialog = await openConfirmation();
    await expect(dialog).toHaveAccessibleDescription(/访谈 A.*1.5 KB.*重新生成/);
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(menu).toHaveFocus());
    await expect(canvas.queryByRole("status")).not.toBeInTheDocument();

    dialog = await openConfirmation();
    await userEvent.click(within(dialog).getByRole("button", { name: "清空缓存" }));
    await expect(await canvas.findByRole("status")).toHaveTextContent("已释放 1.5 KB");
    const emptyCache = canvas.getByRole("button", { name: "访谈 A 的缓存 0 B" });
    await waitFor(() => expect(emptyCache).toHaveFocus());
    await expect(canvas.getByRole("button", { name: /^访谈 A$/ })).toBeInTheDocument();
    await userEvent.click(emptyCache);
    await expect(canvas.getByRole("button", { name: "清空缓存…" })).toBeDisabled();
  },
};
