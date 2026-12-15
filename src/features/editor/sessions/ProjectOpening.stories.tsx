import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { expect, waitFor } from "storybook/test";
import SharedSourceEditor from "../SharedSourceEditor";

const meta = {
  title: "编辑器/打开项目",
  component: SharedSourceEditor,
  args: { path: "/preview/街区访谈.podedit", projectTitle: "街区访谈", onHome() {} },
  beforeEach: () => clearMocks,
} satisfies Meta<typeof SharedSourceEditor>;
export default meta;

export const InitialLoad: StoryObj<typeof meta> = {
  name: "素材先到，剪辑稿读取失败后自动恢复",
  play: async ({ mount }) => {
    let publishAssets!: (assets: unknown) => void;
    let failDocument!: (error: Error) => void;
    let retryDocument!: (document: unknown) => void;
    const assets = new Promise(resolve => { publishAssets = resolve; });
    const initialDocument = new Promise((_, reject) => { failDocument = reject; });
    const document = new Promise(resolve => { retryDocument = resolve; });
    let reads = 0;
    mockIPC((command, args) => {
      if (command === "multitrack_assets") return args && "known" in args && args.known === -1 ? assets : null;
      if (command === "timeline_document") {
        if (reads++ === 0) return initialDocument;
        return document;
      }
      if (command === "speech_action") throw new Error("预览未配置语音任务");
      return [];
    });

    const canvas = await mount();
    await expect(canvas.getByRole("heading", { name: "街区访谈" })).toBeVisible();
    await expect(canvas.getByRole("button", { name: "返回首页" })).toBeEnabled();
    await expect(canvas.getByRole("progressbar", { name: "打开项目" })).toBeInTheDocument();
    publishAssets({ change: 0, assets: [], revision: 0, intents: [] });
    await expect(await canvas.findByText("正在读取剪辑稿和时间线")).toBeVisible();
    failDocument(new Error("剪辑稿暂时无法读取"));
    await expect(await canvas.findByRole("alert")).toHaveTextContent("正在重试");
    await expect(canvas.queryByRole("button", { name: "播放当前音频" })).toBeNull();
    await waitFor(() => expect(reads).toBeGreaterThan(1));
    retryDocument({ sequenceId: "main", revision: 0, change: 0, words: [], canUndo: false, canRedo: false,
      timeline: { sampleRate: 48_000, sampleCount: 0, clips: [] } });
    await expect(await canvas.findByRole("button", { name: "播放当前音频" })).toBeDisabled();
    await expect(canvas.queryByText("正在打开项目")).toBeNull();
  },
};
