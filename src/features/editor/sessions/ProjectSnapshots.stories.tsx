import type { Meta, StoryObj } from "@storybook/react-vite";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { expect, waitFor, within } from "storybook/test";
import ProjectSnapshots from "./ProjectSnapshots";
import "../App.css";
import "../workspace/WorkspaceFrame.css";

const initial = {
  id: 1, parentId: null as number | null, name: "导入素材",
  createdMs: Date.UTC(2026, 0, 12, 10), addedBytes: 180_000,
  durationFrames: 48_000 * 44 * 60, transcriptionPending: 0, alignmentPending: 0,
  active: false, lineageKnown: true,
};

const branching = [
  { ...initial, id: 5, parentId: 4, name: "短版 · 复听修订", active: true, addedBytes: 8_640 },
  { ...initial, id: 4, parentId: 2, name: "粗剪 · 短版", addedBytes: 13_112 },
  { ...initial, id: 3, parentId: 2, name: "粗剪 · 完整版", addedBytes: 18_448 },
  { ...initial, id: 2, name: "转写完成", addedBytes: 240_000 },
];
const legacy = [
  { ...initial, id: 2, name: "试剪前备份", createdMs: initial.createdMs + 3600_000 },
  { ...initial, name: "早期快照", active: true, lineageKnown: false },
];

function Preview() {
  return <div className="desktop editing-workspace">
    <header className="editor-command" aria-label="剪辑工具栏">
      <div className="editor-tools">
        <ProjectSnapshots path="storybook.podedit" revision={1} onRestore={async () => {}} />
      </div>
    </header>
  </div>;
}

function previewData(fixture: typeof branching) {
  return () => {
    let records = fixture.map(item => ({ ...item }));
    let nextId = 6;
    mockIPC((command, args) => {
      if (command !== "project_snapshot") throw new Error("不属于快照预览的命令。");
      const action = (args as { action: { op: string; id?: number; name?: string } }).action;
      switch (action.op) {
        case "list": return records;
        case "rename":
          records = records.map(item => item.id === action.id
            ? { ...item, name: action.name ?? item.name } : item);
          return { id: action.id };
        case "restore":
          records = records.map(item => ({ ...item, active: item.id === action.id }));
          return { revision: nextId, change: nextId };
        case "create":
          records = [{ ...initial, id: nextId++, name: action.name ?? "新快照", active: true,
            parentId: records.find(item => item.active)?.id ?? null, addedBytes: 0 },
          ...records.map(item => ({ ...item, active: false }))];
          return records[0];
        case "delete":
          records = records.filter(item => item.id !== action.id);
          return { releasedBytes: 0 };
        default: throw new Error("未知的快照操作。");
      }
    });
    return () => clearMocks();
  };
}

const meta = { title: "编辑器/工程快照", id: "project-snapshots", component: Preview } satisfies Meta<typeof Preview>;
export default meta;
type Story = StoryObj<typeof meta>;

const showBranch: Story["play"] = async ({ canvasElement }) => {
  const canvas = within(canvasElement);
  canvas.getByRole("button", { name: "工程版本" }).click();
  const current = await canvas.findByText("短版 · 复听修订");
  await waitFor(() => expect(current.closest("[data-active='true']")).not.toBeNull());
  const short = canvas.getByText("粗剪 · 短版").closest("li");
  const long = canvas.getByText("粗剪 · 完整版").closest("li");
  const root = canvas.getByText("转写完成").closest("li");
  expect(short?.contains(current)).toBe(true);
  expect(long?.parentElement).toBe(short?.parentElement);
  expect(root?.contains(short ?? null)).toBe(true);
};

export const BranchDark: Story = {
  name: "版本分叉 · 深色", beforeEach: previewData(branching),
  parameters: { themes: { themeOverride: "深色" } }, play: showBranch,
};

export const BranchLight: Story = {
  name: "版本分叉 · 浅色", beforeEach: previewData(branching),
  parameters: { themes: { themeOverride: "浅色" } }, play: showBranch,
};

export const Legacy: Story = {
  name: "旧快照", beforeEach: previewData(legacy), parameters: { themes: { themeOverride: "深色" } },
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    canvas.getByRole("button", { name: "工程版本" }).click();
    const old = await canvas.findByText("旧快照 · 来源未记录");
    const backup = canvas.getByText("试剪前备份").closest("li");
    expect(old.closest("li")?.parentElement).toBe(backup?.parentElement);
  },
};

export const ModalConfirmation: Story = {
  name: "恢复与删除确认",
  beforeEach: previewData(branching),
  play: async ({ canvasElement, userEvent }) => {
    const canvas = within(canvasElement);
    const screen = within(canvasElement.ownerDocument.body);
    await userEvent.click(canvas.getByRole("button", { name: "工程版本" }));
    const snapshot = await canvas.findByText("粗剪 · 完整版");
    const entry = within(snapshot.closest(".version-entry") as HTMLElement);
    const restore = entry.getByRole("button", { name: "恢复" });

    await userEvent.click(restore);
    let dialog = await screen.findByRole("alertdialog", { name: "恢复快照？" });
    await expect(dialog).toHaveAccessibleDescription(/粗剪 · 完整版/);
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(restore).toHaveFocus());
    await expect(snapshot).toBeVisible();
    await expect(snapshot.closest("[data-active]")).toBeNull();

    await userEvent.click(restore);
    dialog = await screen.findByRole("alertdialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "恢复快照" }));
    await waitFor(() => expect(snapshot.closest("[data-active='true']")).not.toBeNull());

    await userEvent.click(entry.getByRole("button", { name: "删除" }));
    dialog = await screen.findByRole("alertdialog", { name: "删除快照？" });
    await userEvent.click(within(dialog).getByRole("button", { name: "删除快照" }));
    await waitFor(() => expect(canvas.queryByText("粗剪 · 完整版")).not.toBeInTheDocument());
    await waitFor(() => expect(canvas.getByRole("textbox", { name: "快照名称" })).toHaveFocus());
  },
};
