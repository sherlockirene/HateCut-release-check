import { speechTrackKey, type CueIssue, type CueTarget } from "./cueAlignment";
import { retrySpeechBusy } from "./speechBusy";
import type { SpeechAction, SpeechJob, SpeechRepairResult, SpeechStage } from "../../../shared/speechQueue";

type Target = Pick<CueTarget, "assetId" | "stream">;
type Requests = {
  status(): Promise<SpeechJob[]>;
  cues(): Promise<CueIssue[]>;
  control(target: Target, op: SpeechAction): Promise<SpeechJob[]>;
  repair(target: Target, stage?: SpeechStage): Promise<SpeechRepairResult>;
  retry(target: Target, cueIds: string[]): Promise<void>;
};
type View = {
  jobs(value: SpeechJob[]): void;
  issues(value: CueIssue[]): void;
  error(failure: unknown): void;
  unblock(): void;
  wake(): void;
};

export function createSpeechSession(io: Requests, view: View) {
  let closed = false;
  let generation = 0;
  let pending = 0;
  let tail = Promise.resolve();
  let polling: number | undefined;
  let issueRequest = 0;
  let issueStatus = "";
  let issues: CueIssue[] = [];

  async function refresh() {
    if (closed || pending || polling === generation) return;
    const epoch = generation;
    const current = () => !closed && epoch === generation;
    polling = epoch;
    let jobs: SpeechJob[];
    try {
      jobs = await retrySpeechBusy(io.status, current);
    } catch (failure) {
      if (current()) view.error(failure);
      return;
    } finally {
      if (polling === epoch) polling = undefined;
    }
    if (!current()) return;
    view.jobs(jobs);
    const status = JSON.stringify(jobs);
    if (status === issueStatus) return;
    issueStatus = status;
    const request = ++issueRequest;
    const latest = () => current() && request === issueRequest;
    try {
      const result = await retrySpeechBusy(io.cues, latest);
      if (!latest()) return;
      issues = result;
      view.issues(issues);
    } catch {
      // Preserve the last good list and retry even if the next summary is identical.
      if (latest()) issueStatus = "";
    }
  }

  function checkOpen() {
    if (closed) throw new Error("语音任务所属工程已关闭。");
  }

  // Invalidate reads at submission, serialize writes, then reconcile once the queue drains.
  function submit<T>(run: (latest: () => boolean) => Promise<T>): Promise<T> {
    const epoch = ++generation;
    pending++;
    issueStatus = "";
    const result = tail.then(async () => {
      checkOpen();
      return run(() => !closed && epoch === generation);
    }).finally(() => {
      pending--;
      if (!pending && !closed) void refresh();
    });
    tail = result.then(() => {}, () => {});
    return result;
  }

  function retryCues(targets: readonly CueTarget[]) {
    const groups = new Map<string, { target: Target; ids: Set<string> }>();
    for (const { assetId, stream, cueId } of targets) {
      const target = { assetId, stream };
      const key = speechTrackKey(target);
      const group = groups.get(key) ?? { target, ids: new Set<string>() };
      group.ids.add(cueId);
      groups.set(key, group);
    }
    return submit(async () => {
      let started = false;
      for (const { target, ids } of groups.values()) {
        checkOpen();
        await io.retry(target, [...ids]);
        checkOpen();
        view.unblock();
        if (!started) view.wake();
        started = true;
        issues = issues.filter(issue => issue.assetId !== target.assetId ||
          issue.stream !== target.stream || !ids.has(issue.cueId));
        view.issues(issues);
      }
    });
  }

  return {
    refresh,
    retryCues,
    close() { closed = true; },
    control(target: Target, op: SpeechAction) {
      return submit(async latest => {
        const jobs = await io.control(target, op);
        checkOpen();
        if (op !== "pause") view.unblock();
        if (!latest()) return;
        view.jobs(jobs);
        return jobs.find(job => job.assetId === target.assetId && job.stream === target.stream);
      });
    },
    repairReview(target: Target, stage?: SpeechStage) {
      return submit(async () => {
        const result = await io.repair(target, stage);
        checkOpen();
        view.unblock();
        return result;
      });
    },
  };
}
