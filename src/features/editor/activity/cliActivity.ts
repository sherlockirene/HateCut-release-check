import type { CliActivity } from "../../../platform/cliActivity";

export type ActivityView = {
  phase: "idle" | "working" | "complete" | "failed" | "stopped";
  active: boolean;
  call?: CliActivity;
};

export const idleActivity: ActivityView = { phase: "idle", active: false };
const graceMs = 700;
const receiptMs = 1100;

type ActivityState = {
  openedAt: number;
  observed: Map<string, CliActivity>;
  view: ActivityView;
  deadline?: number;
  parallelFailure?: CliActivity;
};

// Activity receipts remain discoverable for 10s, including commands that
// begin and finish between polls. Never slow a running halo or its timeout.
export function activityPollDelay(state: ActivityState, demo: boolean) {
  return demo || state.view.active || state.deadline !== undefined ||
    Array.from(state.observed.values()).some(call => call.status === "running") ? 150 : 600;
}

export function initialActivity(openedAt: number): ActivityState {
  return { openedAt, observed: new Map(), view: idleActivity };
}

export function advanceActivity(state: ActivityState, calls: CliActivity[], now: number): ActivityState {
  const observed = new Map(calls.map((call) => [call.id, call]));
  const previous = state.observed;
  const freshResults = calls.filter((call) => {
    if (call.status === "running") return false;
    const prior = previous.get(call.id);
    return prior ? prior.status === "running" : (call.finishedAt ?? call.startedAt) >= state.openedAt;
  });
  // A killed command may be pruned in the same poll that discovers the released lock.
  for (const call of previous.values()) {
    if (call.status === "running" && !observed.has(call.id)) {
      freshResults.push({ ...call, status: "stopped" });
    }
  }
  const failure = [...freshResults].reverse().find((call) => call.status === "failed") ?? state.parallelFailure;
  const current = [...calls].reverse().find((call) => call.status === "running");

  if (current) {
    const view = state.view.phase === "working" && state.view.call?.id === current.id
      ? state.view : { phase: "working", active: true, call: current } as const;
    return { openedAt: state.openedAt, observed, view, parallelFailure: failure };
  }

  const result = failure ?? freshResults[freshResults.length - 1];
  if (result && result.status !== "running") {
    return {
      openedAt: state.openedAt, observed, deadline: now + graceMs,
      view: { phase: result.status, active: true, call: result },
    };
  }

  if (state.deadline !== undefined && now >= state.deadline) {
    if (state.view.active) {
      return {
        openedAt: state.openedAt, observed,
        deadline: state.view.phase === "failed" ? undefined : now + receiptMs,
        view: { ...state.view, active: false },
      };
    }
    return { openedAt: state.openedAt, observed, view: idleActivity };
  }
  return { ...state, observed };
}

export function dismissActivity(state: ActivityState): ActivityState {
  return { ...state, view: idleActivity, deadline: undefined };
}
