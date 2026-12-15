import { Channel, invoke } from "@tauri-apps/api/core";

export type AppUpdateInfo = {
  channel?: "disabled";
  current: string;
  version: string;
  available: boolean;
  changes: string[];
  automatic: boolean;
  bytes?: number;
};

export function checkAppUpdate() {
  return invoke<AppUpdateInfo>("update_check");
}

export function downloadAppUpdate(version: string) {
  const progress = new Channel<number>();
  const done = invoke<void>("update_download", { version, progress });
  return {
    done,
    onProgress(notify: (value: number) => void) { progress.onmessage = notify; },
  };
}

export function installAppUpdate(version: string) {
  return invoke<void>("update_install", { version });
}
