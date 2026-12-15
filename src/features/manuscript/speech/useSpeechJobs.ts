import { speechTrackState } from "./speechTrackState";
import { createSpeechSession } from "./speechSession";
import { projectBusy, retrySpeechBusy, speechFailure } from "./speechBusy";
import { useEffect, useRef, useState } from "react";
import { updateActiveAlignments, type ActiveAlignment, type TranscriptSaved } from "./speechEvents";

import { speechQueueRequests } from "../../../platform/nativeSpeechQueue";
import {
  createSpeechWorkerRequest, focusSpeechWork, prepareSpeechWorker, readSpeechModels,
  setSpeechEditorLease, signalSpeechPlaybackBudget,
} from "../../../platform/nativeSpeechWorker";
import type { CueIssue, CueTarget, SpeechAction, SpeechCounts, SpeechJob, SpeechModels, SpeechStage } from "../../../shared/speechQueue";

export type { SpeechAction, SpeechCounts, SpeechJob, SpeechRepairResult, SpeechStage } from "../../../shared/speechQueue";

const countFields = ["queued", "running", "done", "failed", "cancelled", "review"] as const;

function equalCounts(a: SpeechCounts | undefined, b: SpeechCounts | undefined) {
  return a === b || Boolean(a && b && countFields.every((key) => a[key] === b[key]));
}

function equalJob(a: SpeechJob, b: SpeechJob) {
  return a.assetId === b.assetId && a.stream === b.stream && a.kind === b.kind && a.queued === b.queued &&
    a.transcribedUs === b.transcribedUs && a.transcriptionTotalUs === b.transcriptionTotalUs &&
    a.manualQueued === b.manualQueued && a.manualRunning === b.manualRunning &&
    a.paused === b.paused && a.reviewed === b.reviewed && a.transcribePending === b.transcribePending && a.runningKind === b.runningKind &&
    a.running === b.running && a.done === b.done && a.failed === b.failed &&
    a.cancelled === b.cancelled && a.review === b.review && a.error === b.error &&
    a.issue?.stage === b.issue?.stage && a.issue?.startUs === b.issue?.startUs && a.issue?.endUs === b.issue?.endUs &&
    equalCounts(a.transcription, b.transcription) && equalCounts(a.alignment, b.alignment) && equalCounts(a.emotions, b.emotions) && equalCounts(a.punctuation, b.punctuation);
}
type Target = { assetId: string; stream: number };

export function useSpeechJobs(path: string, serial: number | undefined, publishTranscript: (event: TranscriptSaved) => Promise<void>) {
  const onTranscript = useRef(publishTranscript);
  onTranscript.current = publishTranscript;
  const [active, setActive] = useState<ActiveAlignment[]>([]);
  const [issues, setIssues] = useState<CueIssue[]>([]);
  const [models, setModels] = useState<SpeechModels | null>();
  const [jobs, setJobs] = useState<SpeechJob[]>([]);
  const [setupError, setSetupError] = useState("");
  const [statusError, setStatusError] = useState("");
  const [workerError, setWorkerError] = useState("");
  const [loading, setLoading] = useState(true);
  const session = useRef<{ path: string; running: boolean; blocked: boolean }>(undefined);
  const latestJobs = useRef<SpeechJob[]>([]);
  const operations = useRef<ReturnType<typeof createSpeechSession>>(undefined);
  const ready = useRef<Promise<void>>(undefined);
  const lastBudget = useRef(0);
  const nextFocus = useRef<{ key: string; timer: number }>(undefined);

  useEffect(() => {
    if (!serial) return;
    const audioSession = serial;
    const current = { path, running: false, blocked: false };
    session.current = current;
    latestJobs.current = [];
    lastBudget.current = 0;
    setJobs([]);
    setActive([]);
    setIssues([]);
    setSetupError("");
    setWorkerError("");
    setStatusError("");
    setLoading(true);
    const isCurrent = () => session.current === current;
    setModels(undefined);
    const loadModels = () => {
      void readSpeechModels(path)
        .then(value => { if (isCurrent()) setModels(value); })
        .catch(() => { if (isCurrent()) setModels(null); });
    };
    loadModels();
    window.addEventListener("focus", loadModels);

    // Coalesce only renderer wakeups, never DB mutations. A commit can
    // change the text without changing revision (e.g. punctuation).
    let watermark: TranscriptSaved | undefined;
    let scheduled: number | undefined;
    let reading = false;
    function scheduleRead() {
      if (!isCurrent() || !watermark || reading || scheduled !== undefined) return;
      scheduled = requestAnimationFrame(() => {
        scheduled = undefined;
        if (!isCurrent() || !watermark) return;
        reading = true;
        const target = watermark;
        watermark = undefined;
        void onTranscript.current(target).finally(() => {
          reading = false;
          scheduleRead();
        });
      });
    }
    function startWorker() {
      if (current.running || current.blocked || session.current !== current) return;
      current.running = true;
      const run = createSpeechWorkerRequest(path, audioSession, (event) => {
        if (session.current !== current) return;
        if (event.phase === "transcriptSaved") {
          if (!watermark || event.change > watermark.change) watermark = event;
          scheduleRead();
          return;
        }
        setActive((previous) => updateActiveAlignments(previous, event));
      });
      setWorkerError("");
      void retrySpeechBusy(run, isCurrent)
        .catch((failure: { message?: string } | string) => {
          if (session.current !== current) return;
          current.blocked = !projectBusy(failure);
          setActive([]);
          setWorkerError(speechFailure(failure, "语音处理无法启动。"));
        })
        .finally(() => { current.running = false; });
    }
    function renewLease() {
      return setSpeechEditorLease(path, true).catch(() => {});
    }
    const tasks = createSpeechSession(speechQueueRequests(path), {
      jobs(status) {
        setLoading(false);
        setStatusError("");
        latestJobs.current = status;
        setJobs((previous) => previous.length === status.length && previous.every((job, i) => equalJob(job, status[i])) ? previous : status);
        if (status.some((job) => speechTrackState(job).shouldRun)) startWorker();
      },
      issues: setIssues,
      wake: startWorker,
      error(failure) {
        setLoading(false);
        setStatusError(speechFailure(failure, "无法读取语音进度。"));
      },
      unblock() {
        current.blocked = false;
        setSetupError("");
        setWorkerError("");
      },
    });
    operations.current = tasks;
    const prepare = () => { ready.current = retrySpeechBusy(() => prepareSpeechWorker(path), isCurrent)
      .catch((failure: { message?: string } | string) => {
        if (session.current === current) setSetupError(speechFailure(failure, "无法准备字级对齐。"));
      })
      .then(async () => {
        if (!isCurrent()) return;
        await renewLease();
        if (isCurrent()) { startWorker(); void tasks.refresh(); }
      }); };
    function componentsChanged() {
      loadModels();
      current.blocked = false;
      prepare();
    }
    window.addEventListener("podcast-components-changed", componentsChanged);
    prepare();
    const lease = window.setInterval(() => { void renewLease().then(startWorker); }, 12_000);
    const timer = window.setInterval(() => void tasks.refresh(), 850);
    return () => {
      tasks.close();
      if (scheduled !== undefined) cancelAnimationFrame(scheduled);
      operations.current = undefined;
      if (session.current === current) session.current = undefined;
      window.removeEventListener("focus", loadModels);
      window.removeEventListener("podcast-components-changed", componentsChanged);
      window.clearInterval(timer);
      window.clearInterval(lease);
      void setSpeechEditorLease(path, false).catch(() => {});
      window.clearTimeout(nextFocus.current?.timer);
      nextFocus.current = undefined;
    };
  }, [path, serial]);

  function tasksForProject() {
    if (!operations.current || session.current?.path !== path) throw new Error("语音任务所属工程已关闭。");
    return operations.current;
  }

  return {
    prepared: () => ready.current,
    models,
    jobs,
    active,
    issues,
    loading,
    setupError: workerError || statusError || setupError,
    async control(target: Target, op: SpeechAction) {
      return tasksForProject().control(target, op);
    },
    async repairReview(target: Target, stage?: SpeechStage) {
      return tasksForProject().repairReview(target, stage);
    },
    async retryCues(targets: readonly CueTarget[]) {
      return tasksForProject().retryCues(targets);
    },
    protectPlayback() {
      const now = performance.now();
      if (lastBudget.current && now - lastBudget.current < 650) return;
      lastBudget.current = now;
      void signalSpeechPlaybackBudget(path).catch(() => {});
    },
    focus(target: Target, atUs: number) {
      if (!latestJobs.current.some((job) => job.assetId === target.assetId && job.stream === target.stream && (job.queued || job.running))) return;
      const key = `${target.assetId}:${target.stream}:${Math.floor(atUs / 8_000_000)}`;
      if (nextFocus.current?.key === key) return;
      window.clearTimeout(nextFocus.current?.timer);
      const timer = window.setTimeout(() => {
        void focusSpeechWork(path, target, Math.max(0, Math.round(atUs))).catch(() => {});
      }, 120);
      nextFocus.current = { key, timer };
    },
  };
}
