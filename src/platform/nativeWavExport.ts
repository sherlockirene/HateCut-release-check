import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";

export function chooseWavExport(defaultPath: string) {
  return save({ defaultPath, filters: [{ name: "WAV", extensions: ["wav"] }] });
}

export function exportTimelineWav(path: string, revision: number, output: string) {
  return invoke<void>("timeline_export", { path, revision, output });
}

export function exportSourceWave(path: string, assetId: string, revision: number, output: string) {
  return invoke<void>("wave_export", { path, assetId, revision, output });
}
