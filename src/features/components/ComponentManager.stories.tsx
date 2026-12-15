import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import ComponentManager from "./ComponentManager";
import "../editor/App.css";

function Preview({ first = false }) {
  const [message, setMessage] = useState("");
  return <main className="project-home-shell">
    <h1>录音工作台</h1>
    <ComponentManager suggest={first} onReady={first ? () => setMessage("继续原音轨转写") : undefined}
      onSubtitle={() => setMessage("选择字幕")} />
    <p role="status">{message}</p>
  </main>;
}
const meta = { title: "项目/模型与组件", id: "component-center", component: Preview } satisfies Meta<typeof Preview>;
export default meta;
type Story = StoryObj<typeof meta>;
export const Home: Story = {};
export const First: Story = { args: { first: true } };
