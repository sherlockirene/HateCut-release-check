import { invoke } from "@tauri-apps/api/core";
import type { CueIssue, CueTarget, SpeechAction, SpeechJob, SpeechRepairResult, SpeechStage } from "../shared/speechQueue";

type Target = Pick<CueTarget, "assetId" | "stream">;

// Transport only. The caller still owns polling, generations, retries and worker leases.
export function speechQueueRequests(path: string) {
  return {
    status: () => invoke<SpeechJob[]>("speech_action", { path, action: { op: "status" } }),
    cues: () => invoke<CueIssue[]>("speech_action", { path, action: { op: "cues" } }),
    control: (target: Target, op: SpeechAction) => invoke<SpeechJob[]>("speech_action", { path, action: { op, ...target } }),
    repair: (target: Target, stage?: SpeechStage) =>
      invoke<SpeechRepairResult>("speech_action", { path, action: { op: "repair_review", ...target, stage } }),
    retry: (target: Target, cueIds: string[]) =>
      invoke<void>("speech_action", { path, action: { op: "retry_cues", ...target, cueIds } }),
  };
}
