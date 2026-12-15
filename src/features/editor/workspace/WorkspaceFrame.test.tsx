import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import App from "../App";
import WorkspaceTimeline from "../../timeline/WorkspaceTimeline";
import { projectTrack, type MediaAsset } from "../../../shared/multitrack";

const asset: MediaAsset = {
  id: "asset-1", path: "/demo/测试素材.mkv", alignmentStatus: "pending", alignedStreams: [],
  media: { startUs: 0, durationUs: 350_000, primaryStreamIndex: 0, tracks: [
    { streamIndex: 0, title: "合并", startUs: 0, durationUs: 350_000 },
    { streamIndex: 1, title: "嘉宾", startUs: 0, durationUs: 350_000 },
  ] },
};

test("主页面明确分区，素材、轨道、独听一步可达", () => {
  const html = renderToStaticMarkup(<App demo={projectTrack(asset).workspace} sourceTrack={{
    name: "测试工程", tracks: asset.media.tracks, primary: 0, track: 0, position: 0, duration: 0.35,
    playing: false, error: "", play() {}, seek() {}, select() {},
  }} sourceLibrary={{ assets: [asset], selected: asset.id, busy: false, choose() {}, add() {} }} />);
  for (const text of ["剪辑工具栏", "素材列表", "测试素材.mkv", "音轨时间线", "独听 嘉宾", "剪辑状态"]) expect(html).toContain(text);
  expect(html).not.toContain('<select aria-label="试听音轨"');
  expect(html).not.toContain('<select aria-label="当前素材"');
});

test("剪后时间线按保留范围重排真实波形，缩短后的时间不再显示已删段", async () => {
  const { arrangeWaveform } = await import("../../../shared/multitrack");
  expect(arrangeWaveform([0.1, 0.2, 0.4, 0.8], 4, [{ start: 2, end: 4 }, { start: 0, end: 1 }], 3)).toEqual([0.4, 0.8, 0.1]);
});

test("无字幕项目在原工作区显示波形剪辑和导出入口", () => {
  const html = renderToStaticMarkup(<App demo={projectTrack(asset).workspace} sourceTrack={{
    name: "波形样稿", tracks: asset.media.tracks, primary: 0, track: 0, position: 0, duration: 0.35,
    playing: false, error: "", play() {}, seek() {}, select() {},
  }} waveActions={{ revision: 0, canUndo: false, canRedo: false, busy: false, status: "已保存",
    range: { start: 0.04, end: 0.13 }, select() {}, remove() {}, mute() {}, undo() {}, redo() {}, export() {},
  }} />);
  for (const label of ["波纹删除", "静音当前轨", "导出 WAV", "拖选底部波形", "00:00.040", 'aria-keyshortcuts="I"', 'aria-keyshortcuts="O"', "设选区起点<kbd>I</kbd>", "设选区终点<kbd>O</kbd>"]) expect(html).toContain(label);
});

test("transport exposes a labeled play button outside the timeline scroller for empty and populated projects", () => {
  for (const duration of [0, 0.35]) {
    const html = renderToStaticMarkup(<App demo={projectTrack(asset).workspace} sourceTrack={{
      name: "主序列", tracks: [], track: 0, position: 0, duration, sequenceOnly: true,
      playing: false, error: "", play() {}, seek() {}, select() {},
    }} />);
    const button = html.match(/<button[^>]+class="transport-play"[^>]*aria-label="播放当前音频"[^>]*>(.*?)<\/button>/);
    expect(button?.[1]).toMatch(/^<svg[^>]*aria-hidden="true"[^>]*>.*<\/svg>$/);
    expect(button?.[0]).toContain('title="播放当前音频"');
    expect(button?.[0].includes("disabled")).toBe(duration === 0);
    expect(html.indexOf('class="transport-strip"')).toBeLessThan(html.indexOf('class="editor-timeline-scroll"'));
    expect(html).toContain('class="editor-timeline-scroll"');
    expect(html).toMatch(/class="editor-wave-button" aria-expanded="false"/);
  }
});

test("折叠时间线只绘制成片或当前源轨的波形", () => {
  const createRow = (id: string, label: string) => ({ id, label, peaks: [0.2, 0.6], clips: [] });
  const common = { duration: 1, cursor: 0, levels: [], expanded: false, auditioning: false,
    onSelect() {}, onSolo() {}, onSeek() {} };
  const sequence = renderToStaticMarkup(<WorkspaceTimeline {...common} sequence={{
    sampleRate: 48_000, sampleCount: 48_000, boundaries: [], words: [], disabled: false, insert() {},
    rows: [createRow("output", "成片"), { ...createRow("track", "合并"), asset: asset.path }],
  }} />);
  const source = renderToStaticMarkup(<WorkspaceTimeline {...common} tracks={{
    name: "源素材", tracks: asset.media.tracks, track: 1, position: 0, duration: 1, playing: false, error: "",
    waveforms: { 0: [0.1, 0.2], 1: [0.2, 0.6] }, play() {}, seek() {}, select() {},
  }} />);
  for (const markup of [sequence, source]) {
    expect(markup.match(/class="timeline-signal" data-active="true"/g)).toHaveLength(1);
    expect(markup).not.toContain('class="timeline-signal" data-active="false"');
  }
});


test("the workspace presents the project title and a persistent manuscript toolbar", () => {
  const html = renderToStaticMarkup(<App projectTitle="街区访谈" demo={projectTrack(asset).workspace}
    sourceTrack={{ name: "主序列", sequenceOnly: true, tracks: [], track: 0, position: 0,
      duration: .35, playing: false, error: "", play() {}, seek() {}, select() {} }} />);
  expect(html).toContain('<h1 title="街区访谈">街区访谈</h1>');
  expect(html).toContain('aria-label="文稿工具栏"');
  const toolbar = html.match(/<header[^>]*aria-label="剪辑工具栏"[^>]*>(.*?)<\/header>/)?.[1];
  expect(toolbar).toMatch(/^<button [^>]*aria-label="隐藏侧栏"/);
  expect(html).toContain('aria-label="调整轨名列宽度"');
});

test("状态栏显示当前语音配置，省略运行环境和校验串", () => {
  const html = renderToStaticMarkup(<App demo={projectTrack(asset).workspace}
    sourceLibrary={{ assets: [asset], busy: false, choose() {}, add() {}, speechModels: {
      transcribe: "sherpa-onnx 2 / sensevoice-small / sha256:example", align: "funasr / fa-zh / sha256:example",
      vad: "Silero VAD / faster-whisper 1.2", punctuate: "CT-Transformer INT8 sha256:example",
    } }} />);
  expect(html).toContain("SenseVoiceSmall");
  expect(html).toContain("Silero VAD");
  expect(html).toContain("fa-zh");
  expect(html).toContain("CT-Transformer INT8");
  expect(html).not.toContain("sha256:");
});
