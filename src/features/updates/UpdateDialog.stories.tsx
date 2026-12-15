import type { Meta, StoryObj } from "@storybook/react-vite";
import * as Alert from "@radix-ui/react-alert-dialog";
import { useState } from "react";
import { expect, within } from "storybook/test";
import { UpdateContent } from "./UpdateDialog";
import ProjectHome from "../projects/ProjectHome";
import "../editor/App.css";

const info = {
  version: "0.1.4", current: "0.1.3", automatic: true, available: true, bytes: 12582912,
  changes: ["改善长文稿的滚动与选区体验。", "修复切换音轨后试听位置偏移的问题。"],
};

function Preview({ initial = "available" }: { initial?: "available" | "downloading" | "ready" | "failed" }) {
  const [stage, setStage] = useState(initial);
  return <>
    <ProjectHome projects={["清晨的录音室", "城市漫步", "夏日音乐会"].map((name, i) => ({
      id: String(i), name, updated: Date.UTC(2026, 11, 12 - i), cacheBytes: 0,
    }))} onImport={() => {}} onOpen={async () => {}} onManage={async () => {}} />
    <Alert.Root defaultOpen>
      <Alert.Portal>
        <Alert.Overlay className="confirmation-dialog-scrim" />
        <Alert.Content className="confirmation-dialog update-dialog">
          <UpdateContent info={info} stage={stage} progress={56}
            onAction={() => setStage(stage === "available" ? "ready" : "available")} />
        </Alert.Content>
      </Alert.Portal>
    </Alert.Root>
  </>;
}

const meta = { id: "app-update", title: "项目/软件更新", component: Preview } satisfies Meta<typeof Preview>;
export default meta;
type Story = StoryObj<typeof meta>;
export const Available: Story = {};
export const Downloading: Story = { args: { initial: "downloading" } };
export const Ready: Story = { args: { initial: "ready" } };
export const Recovery: Story = {
  args: { initial: "failed" },
  play: async ({ canvasElement, userEvent }) => {
    const view = within(canvasElement.ownerDocument.body);
    await userEvent.click(await view.findByText("重试"));
    await userEvent.click(await view.findByText("下载更新"));
    await expect(await view.findByText("安装并重新启动")).toBeVisible();
    await userEvent.keyboard("{Escape}");
    await expect(view.queryByRole("alertdialog")).toBeNull();
  },
};
