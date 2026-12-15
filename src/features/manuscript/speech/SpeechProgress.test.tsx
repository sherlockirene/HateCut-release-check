import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import { TimingSummary, type TaskTimes } from "./TaskTimings";
import SpeechProgress, { SpeechTranscriptSkeleton } from "./SpeechProgress";

const job = { assetId: "asset-1", stream: 0, kind: "transcribe" as const, queued: 8, running: 1,
  done: 3, failed: 0, cancelled: 0, review: 1 };

test("shows actual transcription progress and separates pending review", () => {
  const html = renderToStaticMarkup(<SpeechProgress jobs={[job]} loading={false} hasMedia hasText={false} />);
  expect(html).toContain("正在转写音频");
  expect(html).toContain("4 / 13 段已处理");
  expect(html).toContain("1 段待核对");
  expect(html).toContain("<progress");
});

test("shows queued audio without claiming that inference has started", () => {
  const html = renderToStaticMarkup(<SpeechProgress jobs={[{ ...job, running: 0 }]} loading={false} hasMedia hasText={false} />);
  expect(html).toContain("等待转写");
  expect(html).not.toContain("正在转写音频");
});

test("shows the worker error and a retry action instead of an idle spinner", () => {
  const html = renderToStaticMarkup(<SpeechProgress jobs={[job]} loading={false} hasMedia hasText={false}
    error="模型未配置" onControl={() => {}} />);
  expect(html).toContain("模型未配置");
  expect(html).toContain("重试");
  expect(html).not.toContain("speech-progress-spinner");
});

test("renders a single in-flow skeleton for unfinished transcription and removes it on completion", () => {
  const input = { jobs: [job], loading: false, hasMedia: true };
  const showing = renderToStaticMarkup(<SpeechTranscriptSkeleton {...input} />);
  expect(showing).toContain('data-speech-skeleton="active"');
  expect(showing.match(/<i>/g)).toHaveLength(3);
  const waiting = renderToStaticMarkup(<SpeechTranscriptSkeleton {...input} jobs={[{ ...job, running: 0 }]} />);
  expect(waiting).toContain('data-speech-skeleton="waiting"');
  expect(renderToStaticMarkup(<SpeechTranscriptSkeleton {...input} jobs={[{ ...job, running: 0, queued: 0 }]} />)).toBe("");
  expect(renderToStaticMarkup(<SpeechTranscriptSkeleton {...input} error="模型未配置" />)).toBe("");
});

test("alignment uses a compact manuscript status with no skeleton for existing text", () => {
  const jobs = [{ ...job, kind: "align" as const }];
  expect(renderToStaticMarkup(<SpeechTranscriptSkeleton jobs={jobs} loading={false} hasMedia />)).toBe("");
  const html = renderToStaticMarkup(<SpeechProgress jobs={jobs} loading={false} hasMedia hasText />);
  expect(html).toContain('data-speech-mode="align"');
  expect(html).toContain("正在字级对齐");
  expect(html).not.toContain("speech-progress-spinner");
});

test("does not count cancelled work as processed", () => {
  const cancelled = { ...job, queued: 0, running: 0, done: 5, review: 8, cancelled: 1108 };
  const html = renderToStaticMarkup(<SpeechProgress jobs={[cancelled]} loading={false} hasMedia hasText onControl={() => {}} />);
  expect(html).toContain("13 / 1121 段已处理");
  expect(html).toContain("1108 段取消");
  expect(html).toContain("继续处理");
});

test("distinguishes active alignment from remaining transcription on the same track", () => {
  const jobs = [{ ...job, runningKind: "align" as const, transcribePending: 8 }];
  const html = renderToStaticMarkup(<SpeechProgress jobs={jobs} loading={false} hasMedia hasText />);
  expect(html).toContain("正在字级对齐");
  const remaining = renderToStaticMarkup(<SpeechTranscriptSkeleton jobs={jobs} loading={false} hasMedia hasText />);
  expect(remaining).toContain('data-speech-skeleton="waiting"');
  const last = renderToStaticMarkup(<SpeechTranscriptSkeleton
    jobs={[{ ...jobs[0], transcribePending: 0 }]} loading={false} hasMedia hasText />);
  expect(last).toBe("");
});

test("uses the inline summary as the only idle review entry", () => {
  const review = { ...job, running: 0, queued: 0, review: 2, error: "时间边界校验未通过" };
  const html = renderToStaticMarkup(<SpeechProgress jobs={[review]} loading={false} hasMedia hasText inlineReview />);
  expect(html).toBe("");
});

test("keeps the transcription denominator stable as alignment jobs are added", () => {
  const empty = { queued: 0, running: 0, done: 0, failed: 0, cancelled: 0, review: 0 };
  const initial = { ...job, ...empty, queued: 1122,
    transcription: { ...empty, queued: 1122 }, alignment: empty };
  const working = { ...initial, queued: 1101, running: 1, done: 38, runningKind: "align" as const,
    transcription: { ...empty, queued: 1101, done: 21 }, alignment: { ...empty, running: 1, done: 17 } };
  const render = (jobs: typeof initial[]) => renderToStaticMarkup(
    <SpeechProgress jobs={jobs} loading={false} hasMedia hasText />);
  expect(render([initial])).toContain("<dt>转写</dt><dd><span>0 / 1122 段已处理");
  const markup = render([working]);
  expect(markup).toContain("<dt>转写</dt><dd><span>21 / 1122 段已处理");
  expect(markup).toContain("<dt>字级对齐</dt><dd><span>17 段已处理");
  expect(markup).toContain('<progress aria-label="字级对齐进度"');
  expect(markup).not.toContain("1140");
});

test("a paused track offers distinct continue and failed-segment actions", () => {
  const paused = { ...job, paused: true, running: 0, failed: 1,
    error: "invalid value: integer `-10`, expected u64" };
  const html = renderToStaticMarkup(
    <SpeechProgress jobs={[paused]} loading={false} hasMedia hasText onControl={() => {}} />);
  expect(html).toContain("已暂停");
  expect(html).toContain("继续处理");
  expect(html).toContain("重试失败片段");
  expect(html).not.toContain("技术详情");
  expect(html).not.toContain("expected u64");
  expect(html).not.toContain('data-tone="blocked"');
});

test("running reports the active stage and leaves earlier failures in the details", () => {
  const html = renderToStaticMarkup(<SpeechProgress hasMedia hasText loading={false}
    jobs={[{ ...job, failed: 1, error: "旧错误", runningKind: "align", transcribePending: 8 }]} />);
  expect(html).toContain('data-tone="running"');
  expect(html).toContain("正在字级对齐");
  expect(html).toContain('aria-label="字级对齐进度"');
});

test("review and failure counts open their own stage even with inline sentence review", () => {
  const empty = { queued: 0, running: 0, done: 0, failed: 0, cancelled: 0, review: 0 };
  const html = renderToStaticMarkup(<SpeechProgress hasMedia hasText loading={false} inlineReview
    jobs={[{ ...job, ...empty, review: 399, failed: 9,
      transcription: { ...empty, review: 23 }, alignment: { ...empty, review: 376 },
      punctuation: { ...empty, failed: 9 } }]}
    issues={{ load: async () => ({ items: [], total: 0 }), locate: () => false,
      canLocate: () => false, listen: () => {} }} />);
  expect(html).toContain('aria-label="转写 23 段待核对"');
  expect(html).toContain('aria-label="字级对齐 376 段待核对"');
  expect(html).toContain('aria-label="补标点 9 段失败"');
  expect(html).not.toContain("定位需核对的句子");
});

test("offers batch repair above the list even when a track only has review items", () => {
  const html = renderToStaticMarkup(<SpeechProgress jobs={[{ ...job, queued: 0, running: 0 }]}
    loading={false} hasMedia hasText inlineReview onRepair={async () => ({ alignment: 1, seams: 1 })} />);
  expect(html).toContain("批量尝试修复");
  expect(html).not.toContain("重试失败片段");
});

test("the compact progress view exposes review counts without mounting the review list", () => {
  const html = renderToStaticMarkup(<SpeechProgress jobs={[job]} loading={false} hasMedia hasText
    openReview={() => {}} onRepair={async () => ({ alignment: 0, seams: 0 })} />);
  expect(html).toContain('title="批量重试转写"');
  expect(html).toContain('popover="auto"');
  expect(html).not.toContain(">批量重试<");
  expect(html).not.toContain("批量尝试修复");
  expect(html).not.toContain('class="speech-issues"');
});

test("transcription uses source duration even while dynamic jobs split", () => {
  const html = renderToStaticMarkup(<SpeechProgress jobs={[{ ...job, transcribedUs: 18000000, transcriptionTotalUs: 61000000 }]}
    loading={false} hasMedia hasText={false} />);
  expect(html).toContain("00:18 / 01:01");
  expect(html).toContain('max="61000000" value="18000000"');
});

test("snapshot list uses light dismissal", async () => {
  const { default: ProjectSnapshots } = await import("../../editor/sessions/ProjectSnapshots");
  const html = renderToStaticMarkup(<ProjectSnapshots path="preview" revision={1} onRestore={async () => {}} />);
  expect(html).toContain('popover="auto"');
});

test("compresses repeated seam diagnostics into one short label", async () => {
  const { issueSummary } = await import("./SpeechIssues");
  expect(issueSummary({ ...job, stage: "transcribe", state: "review" },
    "转写接缝时间重叠且文字不同，已保留原有文稿和待核对结果。\n局部复转写未能证实这里是重复或截断，已保留原文。"))
    .toBe("接缝差异");
});

test("shows a labelled candidate, short tag and precise time instead of a repeated reason", async () => {
  const { SpeechIssueCard } = await import("./SpeechIssues");
  const html = renderToStaticMarkup(<SpeechIssueCard
    filter={{ ...job, stage: "transcribe", state: "review" }}
    target={{ startUs: 1012000, endUs: 1080000, current: "后来他们又回到了街口。", text: "后来他们一起回到了街口。" }}
    reason="转写接缝时间重叠且文字不同。" available selected onOpen={() => {}} />);
  expect(html).toContain("后来他们一起回到了街口。");
  expect(html).toContain("默认");
  expect(html).toContain("后来他们又回到了街口。");
  expect(html.match(/class="speech-issue-excerpt"/g)).toHaveLength(2);
  expect(html).toContain("候选");
  expect(html).toContain('title="转写接缝时间重叠且文字不同。"');
  expect(html).toContain("00:00:01.012 – 00:00:01.080");
  expect(html).toContain('aria-pressed="true"');
});

test("正文核对读取失败保留运行状态和暂停操作", () => {
  const html = renderToStaticMarkup(<SpeechProgress jobs={[job]} loading={false} hasMedia hasText
    onControl={() => {}} retryReview={() => {}} />);
  expect(html).toContain("核对信息不完整");
  expect(html).toContain("重新读取");
  expect(html).toContain("正在转写音频");
  expect(html).toContain("暂停处理");
  expect(html).not.toContain("未能启动");
});

test("暂停后手动对齐显示选中内容并可继续，后台收尾才禁用继续", () => {
  const render = (manualRunning: number) => renderToStaticMarkup(<SpeechProgress
    jobs={[{ ...job, paused: true, manualRunning, runningKind: "align" }]}
    loading={false} hasMedia hasText onControl={() => {}} />);
  expect(render(1)).toContain("正在对齐选中内容");
  expect(render(1)).not.toContain("正在暂停");
  expect(render(1)).toContain("继续处理");
  expect(render(1)).not.toMatch(/data-action="resume"[^>]*disabled/);
  expect(render(0)).toContain("正在暂停");
  expect(render(0)).toMatch(/data-action="resume"[^>]*disabled/);
});

test("缺少本地语音时可直接安装，同时保留重试操作", () => {
  const html = renderToStaticMarkup(<SpeechProgress jobs={[job]} loading={false} hasMedia hasText={false}
    error="本地语音组件暂不可用" onControl={() => {}} />);
  expect(html).toContain("安装语音组件");
  expect(html).toContain("重试");
});

test("缺模型时统一展示组件列表并说明本地处理", () => {
  const render = (hasText: boolean) => renderToStaticMarkup(<SpeechProgress jobs={[job]} loading={false} hasMedia hasText={hasText}
    error="本地语音组件暂不可用" onControl={() => {}} />);
  expect(render(false)).toContain("模型与组件");
  expect(render(false)).toContain("音频仅在本机处理");
  expect(render(true)).toContain("模型与组件");
});

test("标点失败卡片直接显示原因", async () => {
  const { SpeechIssueCard } = await import("./SpeechIssues");
  const html = renderToStaticMarkup(<SpeechIssueCard filter={{ ...job, stage: "punctuate", state: "failed" }}
    target={{ startUs: 0, endUs: 120000, text: "原文" }}
    reason="本地未配置标点模型。" available selected onOpen={() => {}} />);
  expect(html).toContain(">模型未配置<");
  expect(html).toContain(">本地未配置标点模型。<");
  expect(html).toContain("原文");
});

test("keeps project timings accessible from the status bar even with no job on the selected track", () => {
  const props = { jobs: [], hasMedia: true, hasText: true, loading: false, timingPath: "fixture.podedit" };
  const html = renderToStaticMarkup(<SpeechProgress {...props} />);
  expect(html).toContain("语音处理详情");
  expect(html).toContain("本轮语音实际耗时");
  expect(html).not.toContain("开始转写");
  expect(html).not.toContain(props.timingPath);
});

test("shows independent wall and stage clocks for parallel work, frozen and reopened", () => {
  const empty = { ms: 0, running: 0, count: 0 };
  const value: TaskTimes = {
    state: "running", elapsedMs: 4000,
    stages: {
      transcribe: { ms: 3000, count: 1, running: 0 },
      align: { ms: 3000, count: 1, running: 1 },
      vad: { ms: 72.3, count: 1, running: 0 },
      prepare: { ms: 300.3, count: 130, running: 0 }, punctuate: empty, annotate: empty,
    },
    waveform: { ms: 6500, count: 1, running: 0 },
  };
  const render = (state: TaskTimes["state"]) =>
    renderToStaticMarkup(<TimingSummary value={{ ...value, state }} />);
  const html = render("running");
  expect(html).toContain("4.00 秒");
  expect(html.match(/3\.00 秒/g)).toHaveLength(2);
  expect(html).toContain("72 毫秒");
  expect(html).toContain("300 毫秒");
  expect(html).toContain("6.50 秒");
  expect(html).toContain("独立计时");
  expect(html).toContain("含等待和暂停");
  expect(html).toContain("运行中");
  expect(render("paused")).toContain("已暂停");
  value.stages.align.running = 0;
  const finished = render("finished");
  expect(finished).toContain("已结束");
  expect(finished).not.toContain("运行中");
  expect(finished).toBe(render("finished"));
  expect(renderToStaticMarkup(<TimingSummary value={null} />)).toContain("暂时无法读取");
});
