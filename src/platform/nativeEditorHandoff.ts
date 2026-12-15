import { invoke } from "@tauri-apps/api/core";

export function connectEditorSkill() {
  return invoke<{ connected: boolean }>("connect_codex");
}

export function copyEditorHandoff(path: string) {
  return invoke<void>("copy_codex_handoff", { path });
}
