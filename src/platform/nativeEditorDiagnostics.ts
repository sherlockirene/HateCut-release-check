import { invoke } from "@tauri-apps/api/core";

export type AgentDebugAction = "open" | "copyPath";
type Session = { id: string; title: string | null; available: boolean };
export type AgentDebugFiles = { progress: boolean; sessions: Session[] };

export function readAgentDebugFiles(path: string) {
  return invoke<AgentDebugFiles>("agent_debug_files", { path });
}

export function openOrCopyAgentDebugFile(path: string, action: AgentDebugAction, session?: string) {
  return invoke<void>("agent_debug_action", { path, action, session });
}

export type SpeechPerformanceAction = "read" | "copy" | "clear" | "stop";
type PerformanceRow = { label: string; backend: string; count: number; firstCount: number;
  meanMs: number; warmMeanMs: number | null; p95Ms: number; rtf: number | null };
export type PerformanceReport = { collecting: boolean; limit: number; rows: PerformanceRow[] };

export function requestSpeechPerformance(path: string, action: SpeechPerformanceAction) {
  return invoke<PerformanceReport>("speech_performance", { path, action });
}

export type TaskTimeMeter = { ms: number; running: number; count: number };
type TimedTask = "prepare" | "vad" | "transcribe" | "align" | "annotate" | "punctuate";
type TaskTimeState = "idle" | "running" | "paused" | "finished" | "interrupted";
export type TaskTimes = { state: TaskTimeState; elapsedMs: number; stages: Record<TimedTask, TaskTimeMeter>; waveform: TaskTimeMeter };

export function readSpeechTaskTimes(path: string) {
  return invoke<TaskTimes>("speech_action", { path, action: { op: "timings" } });
}

export function isProjectTestTimingEnabled(path: string) {
  return invoke<boolean>("project_test_timing", { path });
}

export function recordProjectTestTiming(path: string, event: string, durationMs: number, revision?: number) {
  return invoke<void>("project_test_timing", { path, event, durationMs, revision });
}
