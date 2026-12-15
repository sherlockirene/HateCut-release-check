import { invoke } from "@tauri-apps/api/core";

export type CliActivity = {
  id: string;
  command: string;
  source: "cli" | "codex";
  status: "running" | "complete" | "failed" | "stopped";
  startedAt: number;
  finishedAt?: number | null;
  errorCode?: string | null;
};

export function readCliActivity(path: string) {
  return invoke<CliActivity[]>("project_cli_activity", { path });
}
