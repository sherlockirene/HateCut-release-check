import { invoke } from "@tauri-apps/api/core";
import type { LiveSnapshot, LiveWrite } from "../shared/liveProject";

export function readLiveProjectSince(path: string, change: number) {
  return invoke<LiveSnapshot | null>("live_action", { path, request: { op: "since", change } });
}

export function writeLiveProject(path: string, request: LiveWrite) {
  return invoke<LiveSnapshot>("live_action", { path, request });
}
