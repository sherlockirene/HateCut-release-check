import ComponentManager from "../../components/ComponentManager";
import { speechTrackState } from "./speechTrackState";
import { AlertCircle, ChevronUp, Pause, Play, RotateCcw } from "lucide-react";
import { useId, useRef, useState } from "react";
import type { SpeechAction, SpeechJob, SpeechRepairResult } from "./useSpeechJobs";
import { SpeechIssues, type SpeechIssueAccess, type SpeechIssueFilter, type SpeechIssueState } from "./SpeechIssues";
import { clockLabel } from "../../timeline/WorkspaceTimeline";
import SpeechPerformance from "../../editor/activity/SpeechPerformance";
import { performanceAvailable } from "../../../platform/projectPerformance";
import TaskTimings from "./TaskTimings";
import "./SpeechProgress.css";

type Target = Pick<SpeechJob, "assetId" | "stream">;
export type SpeechControl = (assetId: string, stream: number, op: SpeechAction) => void | Promise<void>;

type Props = {
  jobs: readonly SpeechJob[];
  hasMedia: boolean;
  hasText: boolean;
  loading: boolean;
  timingPath?: string;
  playbackCache?: React.ReactNode;
  inlineReview?: boolean;
  retryReview?: () => void;
  error?: string;
  fallback?: Target;
  onControl?: SpeechControl;
  hasSubtitle?: (target: Target) => boolean;
  subtitleFor?: (target: Target) => (() => void) | undefined;
  openReview?: () => void;
  onRepair?: (target: Target, stage?: keyof typeof stages) => Promise<SpeechRepairResult>;
  issues?: SpeechIssueAccess;
  trackLabel?: (target: Target) => string | undefined;
};

const stages = {
  transcribe: { label: "转写", running: "正在转写音频", counts: "transcription" },
  align: { label: "字级对齐", running: "正在字级对齐", counts: "alignment" },
  annotate: { label: "情绪分析", running: "正在分析情绪", counts: "emotions" },
  punctuate: { label: "补标点", running: "正在补标点", counts: "punctuation" },
} as const;

function pendingTranscription(job: SpeechJob) {
  if (speechTrackState(job).paused) return 0;
  return job.transcribePending ?? (job.kind === "transcribe" ? job.queued + job.running : 0);
}

function stageProgress(job: SpeechJob, stage: keyof typeof stages) {
  const counts = job[stages[stage].counts] ?? (job.kind === stage ? job : undefined);
  if (!counts) return undefined;
  const { done, review, failed, cancelled, queued, running } = counts;
  const timed = stage === "transcribe" && Boolean(job.transcriptionTotalUs);
  const processed = timed ? job.transcribedUs ?? 0 : done + review;
  const total = timed ? job.transcriptionTotalUs! : done + review + failed + cancelled + queued + running;
  const fraction = timed ? [processed, total].map(us => clockLabel(us / 1_000_000).split(".")[0]).join(" / ") : null;
  return { processed, total, fraction,
    review, failed, cancelled, queued };
}

function Stats({ counts, growing, label, selected, onShow }: {
  counts: NonNullable<ReturnType<typeof stageProgress>>; growing: boolean;
  label: string; selected?: SpeechIssueState; onShow?: (state: SpeechIssueState) => void;
}) {
  function issue(state: SpeechIssueState, warning: boolean, text: string) {
    if (!counts[state]) return <span className="speech-empty-count">–</span>;
    return onShow ? <button className="speech-count-link" type="button" data-warning={warning || undefined}
      aria-label={`${label} ${text}`} aria-expanded={selected === state} onClick={() => onShow(state)}>{counts[state]}</button>
      : <span data-warning={warning || undefined} aria-label={text}>{counts[state]}</span>;
  }
  return <>
    <span>{counts.fraction ?? `${growing ? counts.processed : counts.processed + " / " + counts.total} 段已处理`}</span>
    {issue("review", false, `${counts.review} 段待核对`)}
    {issue("failed", true, `${counts.failed} 段失败`)}
    {counts.cancelled > 0 && <span className="speech-cancelled">{counts.cancelled} 段取消</span>}
  </>;
}

type SkeletonProps = Pick<Props, "jobs" | "hasMedia" | "loading" | "error"> & { hasText?: boolean };

export function SpeechTranscriptSkeleton({ jobs, hasMedia, hasText, loading, error }: SkeletonProps) {
  if (!hasMedia || error) return null;
  const pending = jobs.filter((job) => pendingTranscription(job) > 0);
  if (!pending.length && !(loading && !hasText && !jobs.length)) return null;
  const activity = pending.some((job) => job.running && (job.runningKind ?? job.kind) === "transcribe") ? "active" : "waiting";
  return <div className="speech-skeleton" aria-hidden="true" data-speech-skeleton={activity}><i /><i /><i /></div>;
}

function nextStage(job: SpeechJob) {
  if (job.runningKind) return job.runningKind;
  return (Object.keys(stages) as (keyof typeof stages)[]).find((stage) => stageProgress(job, stage)?.queued)
    ?? job.kind ?? "align";
}

// Scope the reader to the *visible*, expanded section. Unmount on dismissal
// (also via Escape / outside click); the next visit always starts collapsed.
export function PerformanceDetails({ path, visible }: { path: string; visible: boolean }) {
  if (!visible || !performanceAvailable) return null;
  return <ExpandedReader key={path} path={path} />;
}

function ExpandedReader({ path }: { path: string }) {
  const [expanded, setExpanded] = useState(false);
  return <details className="task-performance" onToggle={e => setExpanded(e.currentTarget.open)}>
    <summary>性能明细</summary>
    {expanded && <SpeechPerformance path={path} />}
  </details>;
}

export default function SpeechProgress({ timingPath, playbackCache, jobs, hasMedia, hasText, loading, error, fallback, hasSubtitle, subtitleFor, onControl, onRepair, openReview, issues, inlineReview, retryReview, trackLabel }: Props) {
  const [visible, setVisible] = useState(false);
  const [repairing, setRepairing] = useState(false);
  const [repairResult, setRepairResult] = useState<{ track: string; message: string; failed?: boolean }>();
  const [busy, setBusy] = useState<SpeechAction>();
  const [filter, setFilter] = useState<SpeechIssueFilter>();
  const [selectedTrack, setSelectedTrack] = useState<string>();
  const panelId = useId();
  const panel = useRef<HTMLDivElement>(null);
  if (!hasMedia) return null;
  const trackKey = (item: Target) => JSON.stringify([item.assetId, item.stream]);
  const job = jobs.find((item) => trackKey(item) === selectedTrack)
    ?? jobs.find((item) => speechTrackState(item).manual)
    ?? jobs.find((item) => item.running && speechTrackState(item).active)
    ?? jobs.find((item) => speechTrackState(item).active)
    ?? jobs.find((item) => speechTrackState(item).paused)
    ?? jobs.find((item) => item.failed || item.review)
    ?? jobs[0];
  const target = job ?? fallback;
  const { paused, pausing, active, manual, waitingForResume } = speechTrackState(job);
  const stage = job ? nextStage(job) : "transcribe";
  const counts = job && stageProgress(job, stage);
  const growing = Boolean(job && pendingTranscription(job) > 0 && (stage === "align" || stage === "punctuate"));
  const failed = Boolean(job?.failed);
  const review = Boolean(job?.review);
  const blocked = !paused && Boolean(error);
  if (!timingPath && !retryReview && !active && !paused && !blocked && !failed && inlineReview && !((issues || onRepair || openReview) && review)) return null;
  if (!timingPath && !retryReview && !job && !loading && !blocked && hasText) return null;

  const tone = blocked ? "blocked" : paused ? "paused" : active ? "running" : failed || review ? "warning" : "idle";
  let headline = "语音处理完成";
  if (blocked) headline = "语音处理未能启动";
  else if (pausing) headline = "正在暂停";
  else if (paused && manual) headline = job?.manualRunning ? "正在对齐选中内容" : "选中内容等待对齐";
  else if (paused) headline = "已暂停";
  else if (active) headline = job?.running ? stages[stage].running : `等待${stages[stage].label}`;
  else if (failed) headline = "部分片段处理失败";
  else if (review) headline = "有片段待核对";
  else if (loading) headline = "正在读取语音任务…";
  else if (!job) headline = hasText ? "任务概览" : "还没有生成文稿";

  let primary: { op: SpeechAction; label: string; icon: typeof Pause } | undefined;
  if (paused) primary = { op: "resume", label: "继续处理", icon: Play };
  else if (blocked) primary = failed
    ? { op: "retry_failed", label: "重试失败片段", icon: RotateCcw }
    : { op: "enqueue", label: "重试启动", icon: RotateCcw };
  else if (active && !blocked) primary = { op: "pause", label: "暂停处理", icon: Pause };
  else if (!job && !loading && !hasText) primary = { op: "enqueue", label: "开始转写", icon: Play };

  async function run(op: SpeechAction) {
    if (!onControl || !target || busy) return;
    setBusy(op);
    try { await onControl(target.assetId, target.stream, op); }
    finally { setBusy(undefined); }
  }

  const label = target && trackLabel?.(target);
  const selectedFilter = filter && job && trackKey(filter) === trackKey(job) ? filter : undefined;
  function showIssues(stage: keyof typeof stages, state: SpeechIssueState) {
    if (!job) return;
    issues?.stopListening?.();
    setSelectedTrack(trackKey(job));
    setFilter(selectedFilter?.stage === stage && selectedFilter.state === state
      ? undefined : { assetId: job.assetId, stream: job.stream, stage, state });
  }
  async function repair(stage?: keyof typeof stages) {
    if (!job || !onRepair) return;
    setRepairing(true);
    const track = trackKey(job);
    try {
      const { alignment, seams, queued = 0 } = await onRepair({ assetId: job.assetId, stream: job.stream }, stage);
      setRepairResult({ track, message: alignment || seams || queued
        ? `已提交 ${alignment + seams + queued} 项。${paused ? "继续处理后开始。" : "空闲时处理。"}`
        : "当前模型没有可批量重试的片段。" });
    } catch {
      setRepairResult({ track, failed: true, message: "未能提交批量修复，请重试。" });
    } finally { setRepairing(false); }
  }
  return <section className="speech-progress" aria-label="语音处理" data-tone={tone} data-speech-mode={stage}>
    <button className="speech-progress-toggle" type="button" popoverTarget={panelId} aria-label="语音处理详情">
        {blocked || tone === "warning" ? <AlertCircle size={13} className="speech-state-icon" aria-hidden="true" />
          : <span className="speech-progress-dot" aria-hidden="true" />}
        {label && <span className="speech-track-name" title={label}>{label}</span>}
        <strong role={blocked ? "alert" : "status"}>{headline}{retryReview && " · 核对信息不完整"}</strong>
        {active && !blocked && <>
          {counts && counts.total > 0 && <span className="speech-stage-fraction">{counts.fraction ?? (counts.processed + (growing ? " 段" : ` / ${counts.total}`))}</span>}
          <progress max={growing ? undefined : counts?.total || undefined} value={!growing && counts?.total ? counts.processed : undefined}
            aria-label={`${stages[stage].label}进度`} />
        </>}
        <ChevronUp className="speech-disclosure" size={13} aria-hidden="true" />
    </button>
    <div id={panelId} ref={panel} popover="auto" className="speech-progress-panel" onToggle={event => {
      setVisible(event.newState === "open");
      if (event.newState === "closed") {
        issues?.stopListening?.();
        setSelectedTrack(undefined);
        setFilter(undefined);
      }
    }}>
        <header><strong>语音处理</strong>{issues && jobs.length > 1 && job
          ? <select aria-label="核对音轨" value={trackKey(job)} onChange={(event) => {
            setSelectedTrack(event.target.value);
            setFilter(undefined);
            issues.stopListening?.();
          }}>{jobs.map((item) => <option key={trackKey(item)} value={trackKey(item)}>
            {trackLabel?.(item) ?? `音轨 ${item.stream + 1}`}
          </option>)}</select>
          : label && <span>{label}</span>}</header>
        {retryReview && <div className="speech-panel-actions">
          <p>部分正文核对标记未能更新。</p>
          <button type="button" onClick={retryReview}>重新读取</button>
        </div>}
        {job && <div className="speech-columns" aria-hidden="true">
          <span>任务</span><span>处理进度</span><span>待核对</span><span>失败</span>
        </div>}
        {job && <dl>
          {(Object.keys(stages) as (keyof typeof stages)[]).map((key) => {
            const counts = stageProgress(job, key);
            if (!counts?.total) return null;
            return <div className="speech-stage-row" key={key}>
              <dt>{stages[key].label}</dt>
              <dd><Stats counts={counts} growing={pendingTranscription(job) > 0 && key !== "transcribe" && key !== "annotate"}
                label={stages[key].label} selected={selectedFilter?.stage === key ? selectedFilter.state : undefined}
                onShow={openReview ? () => { openReview(); panel.current?.hidePopover(); }
                  : issues ? (state) => showIssues(key, state) : undefined} />
                {openReview && onRepair && (counts.review > 0 || counts.failed > 0) && <button type="button"
                  className="speech-stage-retry" title={`批量重试${stages[key].label}`} aria-label={`批量重试${stages[key].label}`} disabled={repairing} onClick={() => void repair(key)}><RotateCcw size={15} aria-hidden /></button>}</dd>
            </div>;
          })}
        </dl>}
        {playbackCache}
        {timingPath && <TaskTimings key={timingPath} path={timingPath} visible={visible} />}
        {job && onRepair && (review || repairing || repairResult?.track === trackKey(job)) &&
          <div className="speech-panel-actions">
            {!openReview && review && <button type="button" disabled={repairing} onClick={() => void repair()}>
              {repairing ? "正在提交…" : "批量尝试修复"}
            </button>}
            {repairResult?.track === trackKey(job) &&
              <p role={repairResult.failed ? "alert" : "status"}>{repairResult.message}</p>}
          </div>}
        {issues && selectedFilter && job && <SpeechIssues key={`${selectedFilter.stage}:${selectedFilter.state}:${trackKey(job)}`}
          filter={selectedFilter} label={`${stages[selectedFilter.stage].label} · ${selectedFilter.state === "review" ? "待核对" : "失败片段"}`}
          expected={`${stageProgress(job, selectedFilter.stage)?.[selectedFilter.state] ?? 0}:${job.reviewed ?? 0}`}
          access={issues} close={() => { panel.current?.hidePopover(); }} />}
        {waitingForResume > 0 &&
          <p>已排队 {waitingForResume} 个后台片段，继续处理后开始。</p>}
        {paused && <p>{pausing ? "当前片段处理完后暂停。" : "后台处理已暂停。可以编辑、试听或手动对齐选中内容。"}</p>}
        {blocked && <p>{error}</p>}
        {failed && paused && !blocked && <p>重试失败片段后，继续处理时才会执行。</p>}
        <div className="speech-panel-actions">
          {!openReview && failed && onControl && primary?.op !== "retry_failed" &&
            <button type="button" disabled={!!busy} onClick={() => void run("retry_failed")}>重试失败片段</button>}
        </div>
        {timingPath && <PerformanceDetails visible={visible} path={timingPath} />}
    </div>
    {blocked && target && onControl && error?.includes("语音组件") && <ComponentManager key={trackKey(target)} suggest={!hasText && !loading && !hasSubtitle?.(target)} onSubtitle={subtitleFor?.(target)} onReady={() => void run(failed ? "retry_failed" : "enqueue")} />}
    {primary && target && onControl && <button className="speech-progress-action" type="button"
      data-action={primary.op} disabled={pausing || !!busy}
      onClick={() => void run(primary.op)} title={label ? `${primary.label} · ${label}` : undefined}>
      <primary.icon size={13} aria-hidden="true" />{primary.label}
    </button>}
  </section>;
}
