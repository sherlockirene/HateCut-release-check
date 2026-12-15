import { invoke } from "@tauri-apps/api/core";

export type ProjectSnapshot = { id: number; parentId: number | null; lineageKnown: boolean; active: boolean;
  name: string; createdMs: number; addedBytes: number; durationFrames: number; transcriptionPending: number; alignmentPending: number };

export function listProjectSnapshots(path: string) {
  return invoke<ProjectSnapshot[]>("project_snapshot", { path, action: { op: "list" } });
}

export function createProjectSnapshot(path: string, name: string) {
  return invoke<ProjectSnapshot>("project_snapshot", { path, action: { op: "create", name } });
}

export function restoreProjectSnapshot(path: string, id: number, revision: number) {
  return invoke<{ revision: number; change: number }>("project_snapshot", { path, action: { op: "restore", id, revision } });
}

export function renameProjectSnapshot(path: string, id: number, name: string) {
  return invoke<{ id: number }>("project_snapshot", { path, action: { op: "rename", id, name } });
}

export function deleteProjectSnapshot(path: string, id: number) {
  return invoke<{ releasedBytes: number }>("project_snapshot", { path, action: { op: "delete", id } });
}
