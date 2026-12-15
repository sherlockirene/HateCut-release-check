import type { MainSequenceTrace } from "../../../shared/workspace";

export type ReviewTrace = MainSequenceTrace & { id: string };

export function editTraceId(trace: MainSequenceTrace) {
  return trace.moveId ?? trace.deleteId ?? trace.id;
}

export function reviewTraces(traces: Iterable<MainSequenceTrace>) {
  const entries = new Map<string, ReviewTrace>();
  for (const trace of traces) {
    const id = editTraceId(trace);
    if (!id || trace.kind === "insert" || trace.kind === "move_origin") continue;
    const prior = entries.get(id);
    if (!prior || (prior.kind === "delete_partial" && trace.kind === "delete")) {
      entries.set(id, { ...trace, id });
    }
  }
  return [...entries.values()].sort((a, b) => a.frame - b.frame);
}
