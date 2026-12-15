import { invoke } from "@tauri-apps/api/core";

// Visibility only. The native command separately enforces its own build gate.
export const performanceAvailable = import.meta.env.DEV || import.meta.env.VITE_PODCAST_SPEECH_PERF_PREVIEW === "1";

// A window-local desktop preference, not a persisted project or report.
const captureKey = "podcast-speech-capture-v1";
export function readCapturePreference(): boolean {
  try { return localStorage.getItem(captureKey) === "1"; }
  catch { return false; }
}

// Owned by AppShell, not the Home view. OS file events and deferred chooser
// callbacks must consult the latest intent, not the state at listener setup.
export class ProjectPerformance {
  private active?: string;
  private switching = false;

  constructor(private readonly notify: (armed: boolean) => void, private armed = readCapturePreference()) {}

  arm(value: boolean) {
    if (this.switching) return;
    this.armed = value;
    try {
      if (value) localStorage.setItem(captureKey, "1");
      else localStorage.removeItem(captureKey);
    } catch { /* Storage unavailable: honor the choice for this session. */ }
    this.notify(value);
  }

  async leave() {
    if (!this.active) return;
    await invoke("speech_performance", { path: this.active, action: "stop" });
    this.active = undefined;
  }

  // Only called after validation, relinking or creation has yielded the final
  // path. No editor effects (prepare, resume, speech_run) until IPC resolves.
  async enter(path: string, mount: () => void) {
    if (this.switching) throw new Error("正在切换项目，请稍后重试。");
    this.switching = true;
    try {
      if (this.active) await this.leave();
      if (this.armed) {
        await invoke("speech_performance", { path, action: "start" });
        this.active = path;
      }
      try {
        mount();
      } catch (failure) {
        await this.leave();
        throw failure;
      }
    } finally {
      this.switching = false;
    }
  }
}
