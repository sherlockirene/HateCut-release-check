import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import type { MediaAsset } from "../shared/multitrack";

export function probeProjectMedia(input: string) {
  return invoke<MediaAsset["media"]>("project_probe", { input });
}

export function chooseProjectImportMedia(extensions: string[]) {
  return open({ multiple: true, filters: [{ name: "素材与文稿", extensions }] });
}

export function chooseProjectImportSubtitle(extensions: string[]) {
  return open({ filters: [{ name: "字幕和文稿", extensions }] });
}

export function listenForProjectImportDrop(receive: (payload: DragDropEvent) => void) {
  if (isTauri()) return getCurrentWebview().onDragDropEvent(({ payload }) => receive(payload));
}
