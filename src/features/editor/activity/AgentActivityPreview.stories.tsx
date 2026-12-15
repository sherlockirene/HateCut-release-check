import type { Meta, StoryObj } from "@storybook/react-vite";
import { AgentActivityPreview } from "./AgentActivityPreview";
import workbenchMeta from "../workspace/WorkbenchPreview.stories";

const Workbench = workbenchMeta.component;

const meta = {
  id: "agent-activity",
  title: "编辑器/Codex 操作动效",
  component: Workbench,
  beforeEach: workbenchMeta.beforeEach,
  play: workbenchMeta.play,
  args: { scene: "reading" },
  render: (args) => <AgentActivityPreview><Workbench {...args} /></AgentActivityPreview>,
} satisfies Meta<typeof Workbench>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Dark: Story = {
  name: "深色",
  parameters: { themes: { themeOverride: "深色" } },
};

export const Light: Story = {
  name: "浅色",
  parameters: { themes: { themeOverride: "浅色" } },
};
