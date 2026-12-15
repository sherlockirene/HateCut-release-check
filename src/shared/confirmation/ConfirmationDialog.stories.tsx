import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { History, Trash2 } from "lucide-react";
import { expect, waitFor, within } from "storybook/test";
import ConfirmationDialog from "./ConfirmationDialog";
import "./ConfirmationDialogPreview.css";

const snapshot = "晚风电台 · 粗剪第一版";

function SnapshotPreview({ destructive = true, defaultOpen = false }) {
  const [confirmed, setConfirmed] = useState(false);
  const action = destructive ? "删除快照" : "恢复快照";

  return <main className="confirmation-preview">
    <header className="confirmation-preview-toolbar">
      <History size={16} aria-hidden="true" />
      工程快照
    </header>
    <section className="confirmation-preview-main" aria-label="快照列表">
      <h1>晚风电台</h1>
      <ul className="confirmation-preview-list">
        <li>复听修订 <span>当前版本</span></li>
        <li>
          {snapshot}
          <ConfirmationDialog
            defaultOpen={defaultOpen}
            trigger={<button type="button">{action}…</button>}
            title={`${action}？`}
            description={destructive
              ? `删除「${snapshot}」后，将无法从这个快照恢复工程。`
              : `恢复到「${snapshot}」。如果当前工程有未保存的更改，系统会先保存一个恢复点。`}
            confirmLabel={action}
            destructive={destructive}
            icon={destructive ? <Trash2 size={22} /> : <History size={22} />}
            onConfirm={() => setConfirmed(true)}
          />
        </li>
        <li>录音导入 <span>初始版本</span></li>
      </ul>
      {confirmed && <p role="status">已模拟{action}</p>}
    </section>
  </main>;
}

const meta = {
  title: "编辑器/二次确认对话框",
  id: "confirmation-dialog",
  component: SnapshotPreview,
} satisfies Meta<typeof SnapshotPreview>;
export default meta;
type Story = StoryObj<typeof meta>;

export const DestructiveLight: Story = {
  name: "删除快照 · 浅色",
  args: { defaultOpen: true },
  parameters: { themes: { themeOverride: "浅色" } },
};

export const DestructiveDark: Story = {
  name: "删除快照 · 深色",
  args: { defaultOpen: true },
  parameters: { themes: { themeOverride: "深色" } },
};

export const Standard: Story = {
  name: "恢复快照",
  args: { defaultOpen: true, destructive: false },
};

export const Keyboard: Story = {
  name: "键盘与二次确认",
  play: async ({ canvasElement, userEvent }) => {
    const screen = within(canvasElement.ownerDocument.body);
    const trigger = screen.getByRole("button", { name: "删除快照…" });
    await userEvent.click(trigger);

    const dialog = await screen.findByRole("alertdialog", { name: "删除快照？" });
    const cancel = within(dialog).getByRole("button", { name: "取消" });
    const confirm = within(dialog).getByRole("button", { name: "删除快照" });
    await expect(dialog).toHaveAccessibleDescription(`删除「${snapshot}」后，将无法从这个快照恢复工程。`);
    await waitFor(() => expect(cancel).toHaveFocus());
    await userEvent.tab({ shift: true });
    await expect(confirm).toHaveFocus();
    await userEvent.tab();
    await expect(cancel).toHaveFocus();

    const overlay = canvasElement.ownerDocument.querySelector(".confirmation-dialog-scrim");
    if (!overlay) throw new Error("确认对话框缺少遮罩。");
    await userEvent.click(overlay);
    await expect(dialog).toBeVisible();
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(trigger).toHaveFocus());
    await expect(screen.queryByRole("status")).not.toBeInTheDocument();

    await userEvent.click(trigger);
    await userEvent.click(await screen.findByRole("button", { name: "取消" }));
    await waitFor(() => expect(trigger).toHaveFocus());
    await expect(screen.queryByRole("status")).not.toBeInTheDocument();

    await userEvent.click(trigger);
    await userEvent.click(await screen.findByRole("button", { name: "删除快照" }));
    await expect(await screen.findByRole("status")).toHaveTextContent("已模拟删除快照");
    await waitFor(() => expect(trigger).toHaveFocus());
  },
};
