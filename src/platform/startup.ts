import { invoke, isTauri } from "@tauri-apps/api/core";

// Fixed, process-local first-navigation counters. No telemetry, persistent
// storage, project data, resource names or input contents.
export class Launch {
  readonly marks: (number | null)[] = Array(12).fill(null);
  sync: [number, number, number] | null = null;
  mark(index: number, time = performance.now()) {
    if (time >= 0 && Number.isFinite(time)) this.marks[index] ??= time;
  }
  calibrate(before: number, native: number, after: number) {
    if (after >= before && native >= 0 && (!this.sync || after - before < this.sync[2] - this.sync[0])) {
      this.sync = [before, native, after];
    }
  }
}
const launch = new Launch();

export function moduleStarted() { launch.mark(3); }
export function recentLoaded() { launch.mark(8); }
export function sizesLoaded() { launch.mark(9); }

async function calibrate() {
  try {
    const start = performance.now();
    const sample = await invoke<number>("startup_clock");
    launch.calibrate(start, sample, performance.now());
  } catch { /* Relative page times are still useful. */ }
}

export function homeCommitted(button: HTMLButtonElement | null) {
  if (!button || !isTauri() || launch.marks[4] !== null) return;
  launch.mark(4);
  // Keep the first DOM node, not a selector that might match a later mount.
  const controller = new AbortController();
  const first = (event: Event) => {
    if (!event.isTrusted) return;
    if (button.isConnected) launch.mark(10);
    controller.abort();
  };
  for (const name of ["pointerdown", "keydown"]) {
    document.addEventListener(name, first, { capture: true, signal: controller.signal });
  }
  if (document.visibilityState !== "visible") return;
  requestAnimationFrame(() => {
    if (!button.isConnected || document.visibilityState !== "visible") return;
    requestAnimationFrame(() => {
      if (!button.isConnected || document.visibilityState !== "visible") return;
      launch.mark(5);
      setTimeout(() => {
        if (button.isConnected && !button.disabled && document.visibilityState === "visible") {
          launch.mark(6);
          if (import.meta.env.VITE_HATECUT_INTEL_ARTIFACT === "1") {
            void invoke("intel_artifact_home_ready").catch(() => {});
          }
        }
        void calibrate();
      }, 0);
    });
  });
}

export async function copyStartup() {
  const entry = (name: string, type: string) => performance.getEntriesByName?.(name, type)?.[0]?.startTime;
  const nav = performance.getEntriesByType?.("navigation")?.[0] as PerformanceNavigationTiming | undefined;
  launch.mark(0, 0);
  if (nav?.responseStart) launch.mark(1, nav.responseStart);
  launch.mark(2, entry("podcast-document-start", "mark") ?? -1);
  launch.mark(7, entry("first-contentful-paint", "paint") ?? -1);
  launch.mark(11, entry("podcast-js-start", "mark") ?? -1);
  if (!launch.sync || launch.sync[2] - launch.sync[0] > 10) await calibrate();
  await invoke("copy_startup", { sample: { marks: launch.marks, sync: launch.sync } });
}
