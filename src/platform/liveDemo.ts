import { Channel, invoke } from "@tauri-apps/api/core";
import type { SpeechJob } from "../features/manuscript/speech/useSpeechJobs";
import type { CliActivity } from "./cliActivity";

type Failure = "busy" | "invalid" | "stale" | "timeout" | "setup" | "models" | "interrupted";
type Step = "ping" | "check" | "open" | "start" | "seek" | "pause";
export type Instruction = {
  action: Step; ticket: string; expiresAt: number;
  path: string | null; revision: number | null; positionUs: number | null;
};

type View = {
  path: string; revision?: number; cursor: number; duration: number;
  blocked: boolean; ready: boolean; failed: boolean;
  job?: SpeechJob; models: boolean | undefined;
  control(op: "resume" | "pause"): Promise<unknown>;
  seek(seconds: number): boolean;
};

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

// Owned by AppShell for one mounted WebView. The editor supplies its current
// committed state in a layout effect: a dispatched control is NOT an ack.
export class LiveDemo {
  home?: (path?: string) => "busy" | "loading" | "ready";
  view?: View;
  private path?: string;
  private interrupted = false;
  private expected: Step = "check";
  private generation = 0;
  private call?: CliActivity;
  private openTicket?: string;
  read = () => this.call ? [this.call] : [];

  enter(view: View) {
    this.view = view;
    return () => { if (this.view === view) this.view = undefined; };
  }

  leave() {
    this.interrupt();
    const ticket = this.openTicket;
    this.openTicket = this.path = undefined;
    if (ticket) void invoke("demo_release", { ticket }).catch(() => {});
  }

  interrupt = () => { this.interrupted = true; };

  connect() {
    const generation = ++this.generation;
    const events = new Channel<Instruction>();
    events.onmessage = async (step) => {
      if (generation !== this.generation) return;
      const failure = await this.execute(step, generation);
      if (generation === this.generation) {
        await invoke("demo_reply", { ticket: step.ticket, failure }).catch(() => {});
      }
    };
    // StrictMode and HMR can mount and immediately dispose the first effect.
    queueMicrotask(() => {
      if (generation === this.generation) void invoke("demo_bind", { version: 1, events }).catch(() => {});
    });
    const cancel = ["pointerdown", "keydown", "wheel", "drop"] as const;
    for (const name of cancel) window.addEventListener(name, this.interrupt, true);
    return () => {
      this.generation++;
      for (const name of cancel) window.removeEventListener(name, this.interrupt, true);
    };
  }

  async execute(step: Instruction, generation = this.generation): Promise<Failure | null> {
    const { action, path, revision, ticket, expiresAt } = step;
    const guard = () => {
      if (generation !== this.generation) throw "stale";
      if (!Number.isSafeInteger(expiresAt) || Date.now() >= expiresAt - 200) throw "timeout";
      if (this.interrupted) throw "interrupted";
    };
    const wait = async (ready: () => boolean) => {
      for (;;) {
        guard();
        if (ready()) return;
        await sleep(35);
      }
    };
    let failure: Failure | null = null;
    try {
      if (action === "ping") return generation === this.generation && Date.now() < expiresAt ? null : "stale";
      if (action === "check") {
        this.interrupted = false;
        await wait(() => {
          const state = this.home?.();
          if (!state || state === "busy") throw "busy";
          return state === "ready";
        });
        this.expected = "open";
        return null;
      }
      guard();
      if (action !== this.expected || !path || revision === null || !Number.isSafeInteger(revision)) throw "invalid";
      this.expected = "check";
      if (action !== "open" && path !== this.path) throw "stale";
      this.call = { id: ticket, source: "cli", command: "demo " + action, status: "running", startedAt: Date.now() };
      if (action === "open") {
        if (this.home?.(path) !== "ready") throw "busy";
        this.path = path;
        this.openTicket = ticket;
      }
      const current = () => {
        const view = this.view;
        if (!view || view.path !== path || view.revision !== revision) throw "stale";
        if (view.blocked) throw "interrupted";
        if (view.failed) throw "models";
        return view;
      };
      if (action === "open") {
        await wait(() => {
          if (!this.view?.ready) {
            if (this.view?.failed) throw "setup";
            return false;
          }
          const { job } = current();
          return !!job?.paused && job.queued > 0 && job.running === 0;
        });
        this.expected = "start";
      } else if (action === "start") {
        await wait(() => current().models !== undefined);
        guard();
        const view = current();
        if (!view.models) throw "models";
        if (!view.job?.paused || !view.job.queued) throw "stale";
        await view.control("resume");
        await wait(() => {
          const { job } = current();
          if (job?.failed) throw "models";
          return !!job && !job.paused && (job.running > 0 || job.done > 0);
        });
        this.expected = "seek";
      } else if (action === "seek") {
        const { positionUs } = step;
        const view = current();
        if (positionUs !== 32_000_000 || positionUs >= view.duration) throw "invalid";
        if (!view.seek(positionUs / 1_000_000)) throw "interrupted";
        await wait(() => current().cursor === positionUs);
        this.expected = "pause";
      } else {
        await current().control("pause");
        await wait(() => {
          const { job } = current();
          return !!job?.paused && job.running === 0;
        });
      }
      // Let the existing CLI activity indicator present each confirmed step.
      await sleep(700);
      guard();
      current();
    } catch (reason) {
      failure = typeof reason === "string" && ["invalid", "stale", "timeout", "busy", "interrupted", "setup", "models"].includes(reason)
        ? reason as Failure : "setup";
      this.expected = "check";
    } finally {
      if (this.call?.id === ticket) {
        const status = failure === "interrupted" ? "stopped" : failure ? "failed" : "complete";
        this.call = { ...this.call, status, finishedAt: Date.now() };
      }
    }
    return failure;
  }
}
