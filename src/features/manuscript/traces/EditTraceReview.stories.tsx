import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { expect, fireEvent, userEvent, waitFor, within } from "storybook/test";
import App from "../../editor/App";
import { projectMainSequence, type MainSequenceDocument } from "../../../shared/mainSequence";
import { EditTraceDetail, EditTraceSidebar, EditorReviewTabs } from "./EditTraceReview";
import { SpeechReviewPopover } from "../speech/SpeechReviewPopover";
import type { ReviewTrace } from "./traceEntries";
import "../../editor/App.css";
import "./EditTraceReviewStory.css";

const examples: ReviewTrace[] = [
  { id: "cut", kind: "delete", frame: 392000, text: "上次试开也是周二，来了三位。总之周二人不多。", canRestore: true,
    reason: "删去第二次重复的试开经过，保留改到周六后的结果。" },
  { id: "move", kind: "move", frame: 866000, fromFrame: 1482000, text: "旧伞是爷爷送的，所以一直留到现在。", canRestore: true,
    reason: "将这把伞的来历放到维修故事前，听众能先理解它为什么重要。" },
  { id: "old", kind: "delete", frame: 1776000, text: "等一下，我先把桌上的东西拿走。" },
];

function Preview() {
  const [items, setItems] = useState(examples);
  const [id, setId] = useState<string>();
  const [origin, setOrigin] = useState(false);
  const [tab, setTab] = useState<"speech" | "traces">("traces");
  const [host, setHost] = useState<HTMLDivElement | null>(null);
  const selected = items.findIndex(item => item.id === id);
  const trace = items[selected];
  function locate(item: ReviewTrace) { setOrigin(false); setId(item.id); }
  return <main className="trace-story">
    <div className="trace-story-host" ref={setHost}>
      <article className="trace-story-document">
        <h2>周末修理摊</h2>
        <p>最初只有一张借来的折叠桌。{items.includes(examples[0]) && <button data-story-anchor="cut" aria-label="删除痕迹" onClick={() => locate(examples[0])}>删</button>}后来改到周六，第一次就排了十几个人。</p>
        <p>第一位来访者把伞放在桌上。{items.includes(examples[1]) && <button data-story-anchor="move" aria-label="移动痕迹" onClick={() => locate(examples[1])}>移入</button>}师傅先帮她换好了伞骨。</p>
        <p>录音里还提到了轮值。{items.includes(examples[1]) && <button data-story-anchor="origin" onClick={() => { locate(examples[1]); setOrigin(true); }}>移出</button>}</p>
        <p>摊子后来交给附近居民。<button data-story-anchor="old" aria-label="旧剪辑痕迹" onClick={() => locate(examples[2])}>删</button>两班都有搭档。</p>
      </article>
      {host && trace && <SpeechReviewPopover key={id + String(origin)} host={host} label="剪辑痕迹详情" related=".trace-entry,[data-story-anchor]"
        anchor={() => host.querySelector(origin ? '[data-story-anchor="origin"]' : `[data-story-anchor="${id}"]`)} close={() => setId(undefined)}>
        <EditTraceDetail key={trace.id} trace={trace} close={() => setId(undefined)}
          previous={items[selected - 1] && (() => locate(items[selected - 1]))}
          next={items[selected + 1] && (() => locate(items[selected + 1]))}
          peer={trace.kind === "move" ? { label: origin ? "跳到新位置" : "跳到原位", jump: () => setOrigin(!origin) } : undefined}
          restore={async () => setItems(items.filter(item => item.id !== trace.id))} />
      </SpeechReviewPopover>}
    </div>
    <EditorReviewTabs tab={tab} setTab={setTab} speech={<aside className="speech-review-sidebar"><header><h2>语音核对</h2></header><p>当前没有需要核对的片段。</p></aside>}
      traces={<EditTraceSidebar traces={items} active={id} locate={locate} />} />
  </main>;
}

export default { title: "编辑器/剪辑痕迹", id: "edit-trace-review", component: Preview } satisfies Meta<typeof Preview>;
type Story = StoryObj<typeof Preview>;
function scene(initial: string, label: string, theme: string): Story {
  return { parameters: { themes: { themeOverride: theme } }, play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    await canvas.findByRole("button", { name: label }).then(button => button.click());
    const dialog = await canvas.findByRole("dialog", { name: "剪辑痕迹详情" });
    const reason = initial === "old" ? "未记录理由" : examples.find(item => item.id === initial)!.reason!;
    await waitFor(() => expect(within(dialog).getByText(reason)).toBeVisible());
  }};
}
export const Deletion = { ...scene("cut", "删除痕迹", "浅色"), name: "删除 · 浅色" };
export const Movement = { ...scene("move", "移动痕迹", "深色"), name: "移动 · 深色" };
export const Legacy = { ...scene("old", "旧剪辑痕迹", "深色"), name: "旧痕迹 · 未记录理由" };

const movedSequence: MainSequenceDocument = {
  sequenceId: "main", revision: 2, canUndo: false, canRedo: false,
  timeline: { sampleRate: 48_000, sampleCount: 144_000, clips: [] },
  words: ["维修摊已经开始了。", "师傅把工具摆上桌。", "有人带来一把旧伞。"].map((text, index) => ({
    id: `cue-${index}`, clipId: "recording", text, partial: false, paragraphStart: true,
    startFrame: index * 48_000, endFrame: (index + 1) * 48_000,
  })),
  editTraces: [
    { kind: "delete", deleteId: "cut-one", frame: 0, text: "重复的开场" },
    { kind: "move", moveId: "move-one", frame: 96_000, fromFrame: 48_000, text: "有人带来一把旧伞。",
      reason: "把旧伞的来历移到维修过程前。" },
  ],
};
const movedWorkspace = projectMainSequence(movedSequence, []);

export const MovementLifecycle: Story = {
  name: "正文移动痕迹 · 跳转与关闭",
  render: () => <App demo={movedWorkspace} projectTitle="剪辑痕迹回归"
    layoutStorage={{ getItem: () => '{"reviewOpen":true,"reviewTab":"traces"}', setItem() {} }}
    sourceTrack={{ name: "主序列", sequenceOnly: true, track: -1, tracks: [], position: 0, duration: 3,
      playing: false, error: "", play() {}, seek() {}, select() {} }} />,
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    const detail = { name: "剪辑痕迹详情" };
    const destination = () => canvas.findByRole("button", { name: "移入" });
    const origin = () => canvas.findByRole("button", { name: "移出" });
    const open = async (action: string) => {
      try { return await canvas.findByRole("dialog", detail); }
      catch (cause) {
        const message = cause instanceof Error ? cause.message.split("\n", 1)[0] : String(cause);
        throw new Error(`${action}后应有且只有一个剪辑痕迹详情：${message}`);
      }
    };
    const closed = () => waitFor(() => expect(canvas.queryByRole("dialog", detail)).not.toBeInTheDocument());

    await userEvent.click(await destination());
    const first = await open("点击移入");
    await expect(fireEvent.keyDown(first, { key: "x" })).toBe(true);
    await userEvent.keyboard("{Escape}");
    await closed();
    await expect(await destination()).toHaveFocus();

    await userEvent.click(await destination());
    await open("再次点击移入");
    await userEvent.click(canvas.getByRole("article", { name: "逐字稿" }));
    await closed();

    await userEvent.click(await destination());
    await open("点击工具栏前打开详情");
    await userEvent.click(canvas.getByRole("group", { name: "文稿工具栏" }));
    await closed();

    const sidebar = within(canvas.getByRole("complementary", { name: "剪辑痕迹总览" }));
    await userEvent.click(sidebar.getByRole("button", { name: /把旧伞的来历移到维修过程前/ }));
    const back = within(await open("点击侧栏移动痕迹")).getByRole("button", { name: "跳到原位" });
    back.focus();
    await userEvent.keyboard("{Enter}");
    const returned = await open("键盘跳到原位");
    await expect(within(returned).getByRole("button", { name: "跳到新位置" })).toBeVisible();
    await expect(returned).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    await closed();
    await expect(await origin()).toHaveFocus();

    await userEvent.click(await origin());
    await userEvent.click(within(await open("点击移出")).getByRole("button", { name: "跳到新位置" }));
    await userEvent.click(within(await open("返回移入")).getByRole("button", { name: "跳到原位" }));
    await userEvent.click(within(await open("再次跳到原位")).getByRole("button", { name: "上一处" }));
    await expect(within(await open("切换上一处")).getByText("删除痕迹")).toBeVisible();
    await userEvent.keyboard("{Escape}");
    await closed();
  },
};
