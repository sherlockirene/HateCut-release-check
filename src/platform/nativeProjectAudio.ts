import { invoke } from "@tauri-apps/api/core";

export function openProjectAudio(path: string) {
  return invoke<number>("project_audio", { path, action: { op: "open" } });
}

export function projectAudioBusy(path: string, session: number) {
  return invoke<boolean>("project_audio", { path, action: { op: "busy", session } });
}

export function leaveProjectAudio(path: string, session: number, pause: boolean) {
  return invoke<void>("project_audio", { path, action: { op: "leave", session, pause } });
}
