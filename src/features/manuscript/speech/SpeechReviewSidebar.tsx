import { useMemo, useState } from "react";
import { SpeechIssues, type SpeechIssueAccess, type SpeechIssueFilter } from "./SpeechIssues";
import type { SpeechJob } from "./useSpeechJobs";

export const reviewStages = [
  ["transcribe", "转写", "transcription"], ["align", "字级对齐", "alignment"],
  ["punctuate", "补标点", "punctuation"], ["annotate", "情绪分析", "emotions"],
] as const;
const states = [["review", "待核对"], ["failed", "失败"]] as const;

export function SpeechReviewSidebar({ jobs, access, host, trackLabel }: {
  jobs: readonly SpeechJob[]; access: SpeechIssueAccess; host: HTMLElement | null;
  trackLabel(job: SpeechJob): string | undefined;
}) {
  const [stage, setStage] = useState("all");
  const [state, setState] = useState("all");
  const [active, setActive] = useState<string>();
  const key = (j: SpeechJob) => JSON.stringify([j.assetId, j.stream]);
  const [track, setTrack] = useState("all");
  const counts = jobs.flatMap((job) => reviewStages.flatMap(([stage, label, field]) => states.flatMap(([state, stateLabel]) => {
    const count = job[field]?.[state] ?? (job.kind === stage ? job[state] : 0);
    return count ? [{ id: JSON.stringify([key(job), stage, state]), job, stage, state, count, label: label + " · " + stateLabel }] : [];
  })));
  const entries = counts.filter((item) => (track === "all" || key(item.job) === track)
    && (stage === "all" || item.stage === stage) && (state === "all" || item.state === state));
  function clear() { access.stopListening?.(); setActive(undefined); }
  return <aside id="speech-review-sidebar" className="speech-review-sidebar" aria-label="语音核对">
    <header><div className="speech-review-title"><h2>语音核对</h2><span>原素材时间</span></div>
      <div className="speech-review-filters">
        {jobs.length > 1 && <select aria-label="音轨" value={track} onChange={(e) => { clear(); setTrack(e.target.value); }}>
          <option value="all">全部音轨</option>{jobs.map((job) => <option key={key(job)} value={key(job)}>{trackLabel(job) ?? `音轨 ${job.stream + 1}`}</option>)}
        </select>}
        <select aria-label="任务类型" value={stage} onChange={(e) => { clear(); setStage(e.target.value); }}>
          <option value="all">全部任务</option>{reviewStages.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
        </select>
        <select aria-label="任务状态" value={state} onChange={(e) => { clear(); setState(e.target.value); }}>
          <option value="all">全部状态</option>{states.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
        </select>
      </div>
    </header>
    {entries.length ? entries.map((item) => <ReviewGroup key={item.id} {...item} host={host} access={access}
      label={jobs.length > 1 ? `${trackLabel(item.job) ?? "音轨"} / ${item.label}` : item.label}
      active={active === item.id} activate={() => setActive(item.id)} />) : <p>当前没有需要核对的片段。</p>}
  </aside>;
}

function ReviewGroup({ job, stage, state, count, label, ...props }: {
  job: SpeechJob; stage: SpeechIssueFilter["stage"]; state: SpeechIssueFilter["state"]; count: number; label: string;
  access: SpeechIssueAccess; host: HTMLElement | null; active: boolean; activate(): void;
}) {
  const {assetId, stream} = job;
  const filter = useMemo(() => ({assetId, stream, stage, state}), [assetId, stream, stage, state]);
  return <SpeechIssues {...props} filter={filter} label={`${label}（${count}）`} expected={`${count}:${job.reviewed ?? 0}`} />;
}
