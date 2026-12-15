import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

export type ComponentId = "sensevoice" | "align" | "vad" | "punctuate" | "runtime" | "media";
type ComponentPlan = { version: string; download: number; bytes: number; required: number; urls: string[] };
export type ComponentItem = { available?: ComponentPlan; error?: { message: string }; id: ComponentId;
  installed: boolean; version?: string; bytes: number; progress?: { received: number; total: number; phase?: string } };
export type ComponentCatalog = { models: ComponentItem[]; source?: string; override: boolean; hasSpeechPreference?: boolean };
type ComponentOperation = "catalog" | "list" | "install" | "repair" | "update" | "remove" | "pause" | "setup";
type Profile = { id: string; name: string; version: string; worker: string; managed: boolean; punctuation: boolean };
export type NativeProfiles = {
  profiles: Profile[];
  current?: string;
  automatic?: string;
  nativeReady?: boolean;
  override?: boolean;
  fallback?: boolean;
  python?: { available: boolean; reason?: string; detected?: boolean; pinned?: boolean };
};

export function requestComponent(op: ComponentOperation, id = "", input?: string) {
  return invoke<ComponentCatalog>("component_action", { op, id, input: input || null });
}

export function readOrSelectNativeProfiles(id?: string) {
  return invoke<NativeProfiles>("component_action", { op: id ? "select" : "profiles", id: id ?? "", input: null });
}

export function chooseComponentDirectory() {
  return open({ directory: true, multiple: false, title: "选择已签名的组件目录" });
}
