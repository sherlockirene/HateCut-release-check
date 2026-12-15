import type { SpeechJob } from "./useSpeechJobs";

type Track = Pick<SpeechJob, "queued" | "running" | "cancelled" | "paused" | "manualQueued" | "manualRunning">;

export function speechTrackState(job?: Track) {
  const busy = Boolean(job?.queued || job?.running);
  // Legacy cancellation is resumable only after other work has drained.
  const paused = Boolean(job?.paused || (job?.cancelled && !busy));
  const manualRunning = job?.manualRunning ?? 0;
  const manual = Boolean(manualRunning || job?.manualQueued);
  const pausing = paused && (job?.running ?? 0) > manualRunning;
  const active = busy && !paused;
  const waitingForResume = paused && job ? Math.max(0, job.queued - (job.manualQueued ?? 0)) : 0;
  return { paused, pausing, active, manual, waitingForResume, shouldRun: active || manual };
}
