import { expect, fireEvent, userEvent, waitFor, within } from "storybook/test";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import ProjectSnapshots from "../sessions/ProjectSnapshots";
import type { SpeechIssueAccess } from "../../manuscript/speech/SpeechIssues";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { useCallback, useEffect, useMemo, useState } from "react";
import { mainTimelineRows, projectMainSequence, type MainSequenceDocument } from "../../../shared/mainSequence";
import type { MediaAsset, WaveRange } from "../../../shared/multitrack";
import type { CueAlignment } from "../../manuscript/speech/cueAlignment";
import type { Mark } from "../../manuscript/annotations/marks";
import type { SpeechJob } from "../../manuscript/speech/useSpeechJobs";
import App from "../App";
import type { EditorLayoutStorage } from "./editorLayout";

const sampleRate = 48_000;
const duration = 17_934.833;
const chapterStart = 10_712;
const sampleCount = Math.round(duration * sampleRate);
const asset: MediaAsset = {
  id: "interview",
  path: "合成实验_三轨.mkv",
  alignmentStatus: "partial",
  alignedStreams: [0],
  media: {
    startUs: 0, durationUs: Math.round(duration * 1e6), primaryStreamIndex: 0,
    tracks: ["合成", "主持人", "嘉宾"].map((title, streamIndex) => ({
      title, streamIndex, startUs: 0, durationUs: Math.round(duration * 1e6),
    })),
  },
};

// Fictional robot workshop. Keep both character and sentence timing scenarios.
const paragraphs = [
  ["第一台机器人刚通电，调试员就把测试卡片放到了桌上。绿色指示灯亮起，机械手慢慢伸向第一块积木。", "我记得那个声音，齿轮轻轻转了两圈。计时器还没响，蓝色小车就已经出发了。"],
  ["那时实验台上只有两条传送带。积木是什么颜色，要看发牌机送过来哪一张卡。", "每次都是先选最亮的那一块，走到出口才发现方向反了。换了一个传感器，小车就学会了倒车。"],
  ["你后来换了赛道，有没有哪个环节是小车特别容易跑偏的？", "最难的是弯道。每次小车绕过路标，前面的灯都会闪两下，等转弯结束，灯才慢慢恢复到原来的亮度。"],
  ["第二轮测试开始的时候，我们把路标挪到了另一侧。原来黄色的终点线也换成了一排白色圆点。", "小车走到那里停了一下，然后把最后一块积木送进了正确的盒子。"],
  ["你现在会把测试记录保存下来吗？会，下一次更换零件时，还可以用相同的赛道再跑一遍。"],
];

let tick = Math.round(chapterStart * sampleRate);
const words: MainSequenceDocument["words"] = [];
const cueAlignment = new Map<string, CueAlignment>();
for (const [paragraphIndex, sentences] of paragraphs.entries()) {
  for (const [sentenceIndex, sentence] of sentences.entries()) {
    const coarse = paragraphIndex === 2 || paragraphIndex === 3 && sentenceIndex === 1;
    for (const [index, text] of (coarse ? [sentence] : Array.from(sentence)).entries()) {
      const id = `word-${words.length}`;
      const length = Math.round(text.length * 0.27 * sampleRate);
      words.push({
        id, clipId: "recording", wordId: id, text, startFrame: tick, endFrame: tick + length,
        sourceStartFrame: tick, sourceEndFrame: tick + length, partial: false, characterTimed: !coarse,
        emotion: paragraphIndex === 0 && sentenceIndex === 1 ? { id: "example-emotion", emotion: "happy", stream: 0, model: "SenseVoiceSmall", startUs: 0, endUs: 0 } : undefined,
        paragraphStart: index === 0 && sentenceIndex === 0,
        paragraphJoin: index !== 0 || sentenceIndex !== 0,
        heading: paragraphIndex === 0 && index === 0 && sentenceIndex === 0
          ? { level: 1, title: "第一次启动小车" } : undefined,
      });
      if (coarse) {
        const state = paragraphIndex === 3 ? "pending" : sentenceIndex === 0 ? "aligning" : "review";
        cueAlignment.set(id, { assetId: asset.id, stream: 0, cueId: id, state,
          reason: state === "review" ? "对齐结果超出这句的时间边界。" : state === "aligning" ? "正在对齐" : "目前只有句级时间。" });
      }
      tick += length;
    }
    tick += sampleRate / 4;
  }
}

const sequence: MainSequenceDocument = {
  sequenceId: "main", revision: 3, canUndo: false, canRedo: false, words,
  timeline: {
    sampleRate, sampleCount,
    clips: [{ id: "recording", sourceId: asset.id, sourceStartFrame: 0, sourceEndFrame: sampleCount,
      timelineStartFrame: 0, timelineEndFrame: sampleCount }],
  },
};

const peaks = Object.fromEntries([0, 1, 2].map((stream) => [stream,
  Array.from({ length: 960 }, (_, i) => {
    const envelope = Math.pow(Math.abs(Math.sin(i / (12 + stream * 3)) * Math.cos(i / 103 + stream)), 0.7);
    const syllable = 0.35 + 0.65 * Math.abs(Math.sin(i * 3.71) * Math.cos(i * 1.31));
    return 0.035 + envelope * syllable * (stream === 0 ? 0.89 : 0.65);
  }),
]));

const rows = mainTimelineRows(sequence.timeline, [asset], { [asset.id]: peaks });
const previewCuts = [0, 580, 1400, 1460, 2030, 3050, 4600, 6110, 6320, 8550, 9850, 10902, 13290, 14532, duration]
  .map((at) => Math.round(at * sampleRate));
const cutRows = mainTimelineRows({
  ...sequence.timeline,
  clips: previewCuts.slice(0, -1).map((start, index) => ({
    id: `cut-${index}`, sourceId: asset.id, sourceStartFrame: start, sourceEndFrame: previewCuts[index + 1],
    timelineStartFrame: start, timelineEndFrame: previewCuts[index + 1],
  })),
}, [asset], { [asset.id]: peaks });
const workspace = projectMainSequence(sequence, [asset]);
const outlineHeadings: NonNullable<MainSequenceDocument["words"][number]["heading"]>[] = [
  { level: 1, title: "机器人工坊" },
  { level: 2, title: "两条传送带和不同颜色的积木" },
  { level: 3, title: "更换赛道后，最难通过的是弯道" },
  { level: 1, title: "第二轮测试" },
  { level: 2, title: "保存测试记录" },
];
const outlineByWord = new Map(words.filter((word) => word.paragraphStart)
  .map((word, index) => [word.id, outlineHeadings[index]]));
const outlineWorkspace = projectMainSequence({
  ...sequence, words: words.map((word) => ({ ...word, heading: outlineByWord.get(word.id) })),
}, [asset]);
const previewMarks: Mark[] = [
  { id: "preview-keep", type: "keep", origin: "agent", anchor: { scope: "sequence", ids: words.slice(0, 39).map(({ id }) => id) } },
  { id: "preview-quote", type: "quote", origin: "user", anchor: { scope: "sequence", ids: words.slice(-29).map(({ id }) => id) } },
];
const zero = { queued: 0, running: 0, done: 0, failed: 0, cancelled: 0, review: 0 };
const jobs: SpeechJob[] = [{
  ...zero, assetId: asset.id, stream: 0, kind: "transcribe", runningKind: "transcribe", queued: 1072,
  running: 1, done: 88, review: 2, transcribePending: 1067,
  transcription: { ...zero, queued: 1066, running: 1, done: 54 },
  alignment: { ...zero, queued: 6, done: 34, review: 2 },
}];

type Scene = "reading" | "playback" | "processing" | "correction" | "outline" | "controls";
type ProcessingState = "running" | "paused" | "partial" | "blocked";

const previewIssuePosition: SpeechIssueAccess["position"] = (_, fragment) => fragment.startUs / 1_000_000;

const seamExamples = [
  { current: "后来他们又回到了起点。", text: "后来他们一起回到了起点。" },
  { current: paragraphs[0].join(""), text: paragraphs[0].join("").replace("调试员", "操作员").replace("齿轮", "滑轮") },
  { current: paragraphs[2].join(""), text: paragraphs[2].join("").replace("特别容易", "格外容易") },
];

const speechScenes: Record<ProcessingState, SpeechJob> = {
  running: jobs[0],
  paused: { ...jobs[0], paused: true, running: 0, runningKind: undefined, transcribePending: 0,
    transcription: { ...zero, queued: 1067, done: 54 } },
  partial: { ...jobs[0], running: 0, runningKind: undefined, queued: 0, transcribePending: 0,
    transcribedUs: 17934000000, transcriptionTotalUs: 17934000000,
    done: 1194, failed: 6, review: 25, error: "第 1 个字的时间落在送入模型的音频之前，目前保留句级时间。",
    transcription: { ...zero, done: 1118, review: 3 }, alignment: { ...zero, done: 930, failed: 1, review: 22 },
    punctuation: { ...zero, done: 1110, failed: 5 } },
  blocked: { ...jobs[0], running: 0, runningKind: undefined, queued: 0, done: 0, failed: 1121, review: 0,
    transcribePending: 0, transcription: { ...zero, failed: 1121 }, alignment: zero },
};

const previewIssues: SpeechIssueAccess["load"] = async (filter, offset) => {
  const total = filter.stage === "align" && filter.state === "review" ? 22 : filter.stage === "punctuate" ? 5
    : filter.stage === "transcribe" && filter.state === "review" ? seamExamples.length : 1;
  const reason = filter.stage === "transcribe" ? "转写接缝处的文字不一致。"
    : filter.stage === "punctuate" ? "标点模型改动了原字，已保留原文。"
      : "模型返回的结束时间超出片段边界。";
  const items = Array.from({ length: Math.min(20, total - offset) }, (_, index) => {
    const id = offset + index + 1;
    const startUs = (chapterStart + 5 * id) * 1_000_000;
    const endUs = startUs + 4_000_000;
    return { id, startUs, endUs, reason, targets: filter.stage === "transcribe" && filter.state === "review"
      ? [{ startUs, endUs, cueId: "preview-seam-" + id, ...seamExamples[id - 1] }] : filter.stage === "align"
        ? [{ startUs, endUs, cueId: "preview-" + id, text: paragraphs[index % paragraphs.length][0] }] : [] };
  });
  return { items, total, nextOffset: offset + items.length < total ? offset + items.length : null };
};

function Workbench({ scene, processingState = "running", layoutStorage }: {
  scene: Scene; processingState?: ProcessingState; layoutStorage?: EditorLayoutStorage;
}) {
  const [cursor, setCursor] = useState(chapterStart + (scene === "playback" ? 11.5 : 0));
  const [playing, setPlaying] = useState(scene === "playback");
  const [textEdits, setTextEdits] = useState<Record<string, string>>({});
  const previewDocument = useMemo(() => Object.keys(textEdits).length
    ? { ...sequence, words: words.map((word) => ({ ...word, text: textEdits[word.id] ?? word.text })) }
    : sequence, [textEdits]);
  const [range, setRange] = useState<WaveRange>();
  const [processing, setProcessing] = useState(processingState);
  const [reviewed, setReviewed] = useState<number[]>([]);
  const loadIssues = useCallback<SpeechIssueAccess["load"]>(async (filter, offset) => {
    if (filter.stage !== "align" || filter.state !== "review") return previewIssues(filter, offset);
    const pages = await Promise.all([previewIssues(filter, 0), previewIssues(filter, 20)]);
    const remaining = pages.flatMap((page) => page.items).filter((item) => !reviewed.includes(item.id));
    return { items: remaining.slice(offset, offset + 20), total: remaining.length,
      nextOffset: offset + 20 < remaining.length ? offset + 20 : null };
  }, [reviewed]);
  const reviewDetail = useCallback<NonNullable<SpeechIssueAccess["detail"]>>(async ({ chunkId, cueId }) => ({
    revision: 1, current: cueId?.startsWith("preview-seam-") ? seamExamples[chunkId - 1].current : paragraphs[(chunkId - 1) % paragraphs.length][0],
    candidate: cueId?.startsWith("preview-seam-") ? seamExamples[chunkId - 1].text : null, canChange: true,
    startUs: (chapterStart + chunkId * 5) * 1_000_000, endUs: (chapterStart + chunkId * 5 + 4) * 1_000_000,
  }), []);
  const speech = scene === "processing" ? [speechScenes[processing]] : [];
  useEffect(() => {
    if (!playing) return;
    const end = tick / sampleRate;
    const timer = window.setInterval(() => setCursor((at) => at + .12 < end ? at + .12 : chapterStart + 11.5), 120);
    return () => window.clearInterval(timer);
  }, [playing]);

  return <App layoutStorage={layoutStorage} versionControl={<ProjectSnapshots path="preview" revision={1} onRestore={async () => {}} />} projectTitle="合成演示 · 机器人工坊"
    demo={scene === "outline" ? outlineWorkspace : scene === "correction" ? projectMainSequence(previewDocument, [asset]) : workspace}
    sourceMarks={scene === "controls" ? previewMarks : undefined}
    onCorrectText={scene === "correction" ? async (ids, _, text) => { setTextEdits((current) => ({ ...current, [ids[0]]: text })); } : undefined}
    onHome={() => { setPlaying(false); setCursor(chapterStart); }}
    sourceTrack={{
      name: "主序列", sequenceOnly: true, tracks: asset.media.tracks, track: 0, primary: 0, duration,
      position: cursor, playing, error: "",
      play: (at) => {
        if (at !== undefined) setCursor(at);
        setPlaying((wasPlaying) => at !== undefined || !wasPlaying);
      },
      select() {},
      seek: setCursor,
      cache: { ready: [{ start: chapterStart - 100, end: chapterStart + 100 }], active: [] },
    }}
    startAtSource={cursor}
    sourceLibrary={{
      assets: [asset], busy: false, choose() {}, add() {}, importSubtitle() {}, preview() {},
      speechModels: { transcribe: "SenseVoiceSmall", vad: "Silero VAD", align: "fa-zh", punctuate: "CT-Transformer INT8" },
      speechJobs: speech,
      speechRepair: async () => ({ alignment: 8, seams: 23 }),
      speechIssues: {
        load: loadIssues, detail: reviewDetail, position: previewIssuePosition,
        resolve: async ({ chunkId }) => setReviewed((items) => [...items, chunkId]),
        canLocate: () => true,
        locate: (_, fragment) => { setCursor(fragment.startUs / 1_000_000); return true; },
        listen() {},
      },
      speechSetupError: scene === "processing" && processing === "blocked" ? "无法读取本地语音模型配置。" : undefined,
      speechControl: (_assetId, _stream, op) => setProcessing(
        op === "pause" || op === "retry_failed" && processing === "paused" ? "paused" : "running"),
    }}
    cueAlignment={scene === "processing" && processing !== "blocked" ? cueAlignment : undefined}
    onRetryAlignment={async () => { setProcessing("running"); }}
    waveActions={{
      revision: 3, status: "主序列 · 音频版本 3", canUndo: false, canRedo: false, busy: false,
      range, select: setRange, remove() { setRange(undefined); }, mute() {}, undo() {}, redo() {}, export() {},
    }}
    sequenceTimeline={{
      sampleRate, sampleCount, rows: scene === "controls" ? cutRows : rows,
      boundaries: scene === "controls" ? previewCuts : [0, sampleCount], words, disabled: false, insert() {},
    }} />;
}

function showAsset(canvasElement: HTMLElement) {
  canvasElement.ownerDocument.documentElement.lang = "zh-CN";
  canvasElement.querySelector<HTMLDetailsElement>(".library-asset")?.setAttribute("open", "");
}

const meta = {
  title: "编辑器/主工作区",
  component: Workbench,
  beforeEach() {
    const snapshots = [{ id: 1, name: "转写完成", createdMs: Date.now(), durationFrames: sampleCount, addedBytes: 4096 }];
    let id = 1;
    mockIPC((command, args) => {
      if (command !== "project_snapshot") return;
      const action = (args as { action: { op: string; name: string; id: number } }).action;
      if (action.op === "list") return [...snapshots];
      if (action.op === "create") snapshots.unshift({ id: ++id, name: action.name, createdMs: Date.now(), durationFrames: sampleCount, addedBytes: 0 });
      if (action.op === "delete") snapshots.splice(snapshots.findIndex(item => item.id === action.id), 1);
      return { revision: 1, change: 1 };
    });
    return () => clearMocks();
  },
  play: ({ canvasElement }: { canvasElement: HTMLElement }) => showAsset(canvasElement),
} satisfies Meta<typeof Workbench>;
export default meta;

type Story = StoryObj<typeof meta>;
export const Reading: Story = { name: "文稿阅读", args: { scene: "reading" } };
const Outline: Story = {
  args: { scene: "outline" },
  play: async ({ canvasElement }) => {
    canvasElement.ownerDocument.documentElement.lang = "zh-CN";
    const canvas = within(canvasElement);
    await userEvent.click(canvas.getByRole("tab", { name: "大纲" }));
    const outline = within(canvas.getByRole("navigation", { name: "文稿大纲" }));
    const toggle = outline.getByRole("button", { name: "折叠「机器人工坊」" });
    const child = outline.getByRole("button", { name: outlineHeadings[1].title });
    toggle.focus();
    await userEvent.keyboard("{Enter}");
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await expect(child).not.toBeVisible();
    await userEvent.keyboard(" ");
    await expect(child).toBeVisible();
    await userEvent.click(child);
    await expect(child).toHaveAttribute("aria-current", "location");
  },
};
export const OutlineLight: Story = { ...Outline, name: "文稿大纲 / 浅色", parameters: { themes: { themeOverride: "浅色" } } };
export const OutlineDark: Story = { ...Outline, name: "文稿大纲 / 深色", parameters: { themes: { themeOverride: "深色" } } };
export const Playback: Story = { name: "试听与定位", args: { scene: "playback" } };
export const PlaybackLight: Story = { ...Playback, name: "逐字试听 / 浅色", parameters: { themes: { themeOverride: "浅色" } } };
export const PlaybackDark: Story = { ...Playback, name: "逐字试听 / 深色", parameters: { themes: { themeOverride: "深色" } } };
export const Processing: Story = { name: "转写和对齐", args: { scene: "processing" } };

const Sidebars: Story = {
  args: { scene: "reading" },
  play: async ({ canvasElement }) => {
    canvasElement.ownerDocument.documentElement.lang = "zh-CN";
    const canvas = within(canvasElement);
    const asset = canvasElement.querySelector<HTMLDetailsElement>(".library-asset")!;
    const summary = asset.querySelector("summary")!;
    asset.open = false;
    await userEvent.click(summary);
    await waitFor(() => expect(asset).toHaveAttribute("open"));
    await expect(getComputedStyle(summary).listStyleType).toBe("none");
    await expect(summary.querySelectorAll(".library-disclosure")).toHaveLength(1);
    await userEvent.click(summary);
    await waitFor(() => expect(asset).not.toHaveAttribute("open"));

    const leftToggle = canvas.getByRole("button", { name: "隐藏侧栏" });
    await expect(leftToggle.querySelector("svg")).toHaveClass("lucide-panel-left");
    await userEvent.click(leftToggle);
    await waitFor(() => expect(leftToggle).toHaveAttribute("aria-expanded", "false"));
    await expect(leftToggle.querySelector("svg")).toHaveClass("lucide-panel-left");
    await userEvent.click(leftToggle);
    await waitFor(() => expect(leftToggle).toHaveAttribute("aria-expanded", "true"));

    const marksTab = canvas.getByRole("tab", { name: "标记" });
    await userEvent.click(marksTab);
    const rightToggle = canvas.getByRole("button", { name: "语音核对" });
    const leftPanel = canvas.getByTestId("editor-library");
    const leftWidth = leftPanel.offsetWidth;
    await userEvent.click(leftToggle);
    await waitFor(() => expect(leftPanel.offsetWidth).toBe(0));
    await userEvent.click(rightToggle);
    const rightTab = await canvas.findByRole("tab", { name: "语音核对", selected: true });
    const rightPanel = canvas.getByTestId("editor-speech-review");
    await waitFor(() => expect(rightPanel.offsetWidth).toBeGreaterThan(0));
    await expect(leftPanel.offsetWidth).toBe(0);
    const rightWidth = rightPanel.offsetWidth;

    await userEvent.click(leftToggle);
    await waitFor(() => expect(leftPanel.offsetWidth).toBe(leftWidth));
    await expect(rightPanel.offsetWidth).toBe(rightWidth);
    await expect(rightTab).toHaveAttribute("aria-selected", "true");
    const marksStyle = getComputedStyle(marksTab);
    const rightStyle = getComputedStyle(rightTab);
    await expect(marksTab).toHaveAttribute("aria-selected", "true");
    await expect(marksStyle.backgroundColor).toBe(rightStyle.backgroundColor);
    await expect(marksStyle.color).toBe(rightStyle.color);

    await userEvent.click(canvas.getByRole("tab", { name: "剪辑痕迹" }));
    await userEvent.click(rightToggle);
    await waitFor(() => expect(rightToggle).toHaveAttribute("aria-expanded", "false"));
    await expect(leftPanel.offsetWidth).toBe(leftWidth);
    await expect(marksTab).toHaveAttribute("aria-selected", "true");
    await userEvent.click(rightToggle);
    await waitFor(() => expect(rightToggle).toHaveAttribute("aria-expanded", "true"));
    await waitFor(() => expect(canvas.getByTestId("editor-speech-review").offsetWidth).toBe(rightWidth));
    await expect(leftPanel.offsetWidth).toBe(leftWidth);
    await userEvent.click(leftToggle);
    await waitFor(() => expect(leftPanel.offsetWidth).toBe(0));
    await expect(canvas.getByTestId("editor-speech-review").offsetWidth).toBe(rightWidth);
    await expect(await canvas.findByRole("tab", { name: "剪辑痕迹" })).toHaveAttribute("aria-selected", "true");
  },
};
export const SidebarsLight: Story = { ...Sidebars, name: "左右侧栏 / 浅色", parameters: { themes: { themeOverride: "浅色" } } };
export const SidebarsDark: Story = { ...Sidebars, name: "左右侧栏 / 深色", parameters: { themes: { themeOverride: "深色" } } };

const Controls: Story = {
  args: { scene: "controls" },
  play: async ({ canvasElement }) => {
    canvasElement.ownerDocument.documentElement.lang = "zh-CN";
    const canvas = within(canvasElement);
    await userEvent.click(canvas.getByRole("tab", { name: "标记" }));
    const marks = within(canvas.getByRole("region", { name: "标记筛选" }));
    await expect(marks.queryByRole("heading")).toBeNull();
    const purpose = marks.getByRole("combobox", { name: "用途" });
    const origin = marks.getByRole("combobox", { name: "来源" });
    await expect(purpose.getBoundingClientRect().top).toBe(origin.getBoundingClientRect().top);
    await userEvent.selectOptions(purpose, "highlights");
    await expect(marks.getByRole("button", { name: /金句/ })).toBeVisible();
    await expect(marks.queryByRole("button", { name: /重点保留/ })).toBeNull();
    await userEvent.selectOptions(origin, "agent");
    await expect(marks.getByText("没有符合条件的标记。")).toBeVisible();
    await userEvent.selectOptions(purpose, "");
    await userEvent.selectOptions(origin, "");

    const play = canvas.getByRole("button", { name: "播放当前音频" });
    await expect(play.textContent).toBe("");
    await expect(getComputedStyle(play).backgroundColor)
      .toBe(getComputedStyle(canvas.getByRole("button", { name: "导出 WAV" })).backgroundColor);
    await userEvent.click(play);
    await userEvent.click(await canvas.findByRole("button", { name: "暂停播放" }));
    await userEvent.click(canvas.getByRole("button", { name: "展开波形" }));
    const remove = canvas.getByRole("button", { name: "删除并合拢" });
    await expect(remove).toBeDisabled();
    const setStart = canvas.getByRole("button", { name: /^设选区起点/ });
    const setEnd = canvas.getByRole("button", { name: /^设选区终点/ });
    await expect(within(setStart).getByText("I")).toBeVisible();
    await expect(within(setEnd).getByText("O")).toBeVisible();
    await userEvent.click(setStart);
    await fireEvent.change(canvas.getByRole("slider", { name: "时间尺播放头" }), { target: { value: chapterStart + 15 } });
    await userEvent.click(setEnd);
    await expect(remove).toBeEnabled();

    await userEvent.click(canvas.getByRole("button", { name: "放大时间线" }));
    await expect(canvas.getByRole("group", { name: "时间线缩放" })).toHaveTextContent("1.25×");
    await userEvent.click(canvas.getByRole("button", { name: "折叠波形" }));
    await expect(canvas.queryByRole("group", { name: "时间线缩放" })).toBeNull();
    const output = canvasElement.querySelector('[data-sequence-lane="output"]')!;
    await expect(output.querySelector(".timeline-signal")).toBeVisible();
    await expect(output.querySelector(".wave-selection")).toBeVisible();
    const compactSeek = canvas.getByRole("slider", { name: "定位成片" });
    await expect(compactSeek).toBeEnabled();
    await fireEvent.change(compactSeek, { target: { value: chapterStart + 16 } });
    await expect(compactSeek).toHaveAttribute("aria-valuetext", "02:58:48.000");
    await expect(canvasElement.querySelectorAll(".timeline-signal")).toHaveLength(1);
    await userEvent.click(canvas.getByRole("button", { name: "展开波形" }));
    await expect(canvas.getByRole("group", { name: "时间线缩放" })).toBeVisible();
    const sources = [...canvasElement.querySelectorAll(".sequence-lane:not(.active)")];
    await expect(sources).toHaveLength(3);
    for (const lane of sources) {
      await expect(output.getBoundingClientRect().height).toBeGreaterThan(lane.getBoundingClientRect().height);
    }
    await expect(output.querySelectorAll(".sequence-clip > span")).toHaveLength(1);
    await expect(output.querySelectorAll(".sequence-clip")).toHaveLength(previewCuts.length - 1);
  },
};
export const ControlsLight: Story = { ...Controls, name: "筛选与波形工具 / 浅色", parameters: { themes: { themeOverride: "浅色" } } };
export const ControlsDark: Story = { ...Controls, name: "筛选与波形工具 / 深色", parameters: { themes: { themeOverride: "深色" } } };

function LayoutPreview() {
  const [storage] = useState<EditorLayoutStorage>(() => {
    const items = new Map<string, string>();
    return { getItem: key => items.get(key) ?? null, setItem: (key, value) => { items.set(key, value); } };
  });
  const [opened, setOpened] = useState(0);
  return <>
    <button style={{ position: "fixed", right: 12, bottom: 28, zIndex: 5 }}
      onClick={() => setOpened(opened + 1)}>重新打开工作区</button>
    <Workbench key={opened} scene="reading" layoutStorage={storage} />
  </>;
}

export const LayoutPreferences: Story = {
  args: { scene: "reading" },
  name: "恢复工作区布局",
  render: () => <LayoutPreview />,
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    const width = (id: string) => canvasElement.querySelector(`#${id}`)!.getBoundingClientRect().width;
    const height = () => canvasElement.querySelector("#editor-timeline")!.getBoundingClientRect().height;
    const resize = async (label: string, key: string) => {
      canvas.getByRole("separator", { name: label }).focus();
      await userEvent.keyboard(key);
    };

    const expandWave = canvas.getByRole("button", { name: "展开波形" });
    await expect(expandWave).toHaveAttribute("aria-expanded", "false");
    const initialHeight = height();
    await resize("调整时间线高度", "{ArrowUp}");
    await waitFor(() => expect(height()).toBeGreaterThan(initialHeight));
    const compactHeight = height();
    await userEvent.click(expandWave);
    const expandedHeight = height();
    await resize("调整时间线高度", "{ArrowUp}");
    await waitFor(() => expect(height()).toBeGreaterThan(expandedHeight));
    const waveHeight = height();

    await resize("调整侧栏宽度", "{ArrowRight}");
    const left = width("editor-library");
    await expect(left).toBeGreaterThan(224);
    await userEvent.click(canvas.getByRole("button", { name: "语音核对" }));
    await waitFor(() => expect(width("editor-speech-review")).toBeGreaterThan(0));
    const initialRight = width("editor-speech-review");
    await resize("调整核对侧栏宽度", "{ArrowLeft}");
    await waitFor(() => expect(width("editor-speech-review")).toBeGreaterThan(initialRight));
    const right = width("editor-speech-review");
    await userEvent.click(await canvas.findByRole("tab", { name: "剪辑痕迹" }));
    await userEvent.click(canvas.getByRole("button", { name: "剪辑痕迹", pressed: true }));
    await userEvent.click(canvas.getByRole("button", { name: "隐藏侧栏" }));

    await userEvent.click(canvas.getByRole("button", { name: "重新打开工作区" }));
    await waitFor(() => expect(height()).toBeCloseTo(waveHeight, 0));
    await expect(width("editor-library")).toBe(0);
    await expect(width("editor-speech-review")).toBeCloseTo(right, 0);
    await expect(canvas.getByRole("tab", { name: "剪辑痕迹" })).toHaveAttribute("aria-selected", "true");
    await expect(canvas.getByRole("button", { name: "剪辑痕迹" })).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(canvas.getByRole("button", { name: "显示侧栏" }));
    await waitFor(() => expect(width("editor-library")).toBeCloseTo(left, 0));
    await userEvent.click(canvas.getByRole("button", { name: "折叠波形" }));
    await waitFor(() => expect(height()).toBeCloseTo(compactHeight, 0));
  },
};

function speechStory(processingState: ProcessingState, theme: "浅色" | "深色"): Story {
  return { args: { scene: "processing", processingState }, parameters: { themes: { themeOverride: theme } } };
}

async function checkNeutralActions({ canvasElement }: { canvasElement: HTMLElement }) {
  showAsset(canvasElement);
  const canvas = within(canvasElement);
  const traces = canvas.getByRole("button", { name: "剪辑痕迹", pressed: true });
  const resume = canvas.getByRole("button", { name: "继续处理" });
  const foreground = getComputedStyle(canvasElement.querySelector(".editing-workspace")!).color;
  const selected = getComputedStyle(traces).backgroundColor;
  await expect(getComputedStyle(traces).color).toBe(foreground);
  await expect(getComputedStyle(resume).color).toBe(foreground);
  await userEvent.click(traces);
  await expect(traces).toHaveAttribute("aria-pressed", "false");
  await expect(getComputedStyle(traces).color).toBe(foreground);
  await expect(getComputedStyle(traces).backgroundColor).not.toBe(selected);
  await userEvent.click(traces);
  await expect(traces).toHaveAttribute("aria-pressed", "true");
}

export const SpeechRunningLight = { ...speechStory("running", "浅色"), name: "语音处理 / 浅色 / 运行中" };
export const SpeechPausedLight: Story = { ...speechStory("paused", "浅色"), name: "语音处理 / 浅色 / 已暂停", play: checkNeutralActions };
export const SpeechPartialLight = { ...speechStory("partial", "浅色"), name: "语音处理 / 浅色 / 单段失败" };
export const SpeechBlockedLight = { ...speechStory("blocked", "浅色"), name: "语音处理 / 浅色 / 整轨阻塞" };
export const SpeechRunningDark = { ...speechStory("running", "深色"), name: "语音处理 / 深色 / 运行中" };
export const SpeechPausedDark: Story = { ...speechStory("paused", "深色"), name: "语音处理 / 深色 / 已暂停", play: checkNeutralActions };
export const SpeechPartialDark = { ...speechStory("partial", "深色"), name: "语音处理 / 深色 / 单段失败" };
export const SpeechBlockedDark = { ...speechStory("blocked", "深色"), name: "语音处理 / 深色 / 整轨阻塞" };

async function showReview({ canvasElement }: { canvasElement: HTMLElement }) {
  showAsset(canvasElement);
  canvasElement.querySelector<HTMLButtonElement>('button[aria-label="语音核对"]')!.click();
}

export const SpeechReviewLight: Story = { ...speechStory("partial", "浅色"), name: "核对片段 / 浅色", play: showReview };
export const SpeechReviewDark: Story = { ...speechStory("partial", "深色"), name: "核对片段 / 深色", play: showReview };

async function showDialog(context: { canvasElement: HTMLElement }) {
  await showReview(context);
  const first = await waitFor(() => {
    const card = context.canvasElement.querySelector<HTMLButtonElement>(".speech-issue-entry");
    if (!card) throw new Error("等待核对列表");
    return card;
  });
  first.click();
}

export const SpeechDialogLight: Story = { ...SpeechReviewLight, name: "核对浮窗 / 浅色", play: showDialog };
export const SpeechDialogDark: Story = { ...SpeechReviewDark, name: "核对浮窗 / 深色", play: showDialog };

export const TextCorrection: Story = { name: "正文校正", args: { scene: "correction" } };
