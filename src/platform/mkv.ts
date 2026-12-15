import { invoke, isTauri } from "@tauri-apps/api/core";

const chunkSize = 4 * 1024 * 1024;

export async function extractMkv(file: File): Promise<Blob> {
  if (!isTauri()) throw new Error("请用桌面应用导入 MKV。网页可导入 WAV、MP3 或 M4A。");
  const id = await invoke<string>("mkv_start");
  try {
    for (let offset = 0; offset < file.size; offset += chunkSize) {
      const bytes = await file.slice(offset, offset + chunkSize).arrayBuffer();
      await invoke("mkv_chunk", bytes, { headers: { "x-media-upload": id } });
    }
    const response = await invoke<ArrayBuffer | number[]>("mkv_finish", { id });
    return new Blob([Array.isArray(response) ? Uint8Array.from(response) : response], { type: "audio/wav" });
  } finally {
    await invoke("mkv_cancel", { id }).catch(() => {});
  }
}
