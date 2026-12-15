import type { SpeechIssueAccess, SpeechIssueFilter, SpeechIssueTarget } from "./SpeechIssues";
import { retrySpeechRequest } from "./speechBusy";
import type { SpeechJob } from "./useSpeechJobs";

type Gap = {
  id: string;
  chunkId: number;
  filter: SpeechIssueFilter;
  target: SpeechIssueTarget;
  conflict: boolean;
};

type Group = {
  filter: SpeechIssueFilter;
  count: number;
  reviewed?: number;
  gaps: Gap[];
  incomplete: boolean;
};

// A group owns a complete set of pages. Its identity also invalidates late reads.
export function createReviewReader(load: SpeechIssueAccess["load"], changed: () => void) {
  const groups = new Map<string, Group>();

  async function read(key: string, group: Group) {
    const current = () => groups.get(key) === group;
    const { filter } = group;
    const gaps: Gap[] = [];
    try {
      let offset = 0;
      while (current()) {
        const page = await retrySpeechRequest(() => load(filter, offset), current, () => true);
        if (!current()) return;
        for (const item of page.items) {
          gaps.push({ id: `asr-gap-${item.id}`, chunkId: item.id, filter,
            target: item.targets[0] ?? item, conflict: item.targets.length > 0 });
        }
        if (page.nextOffset == null) break;
        offset = page.nextOffset;
      }
      group.gaps = gaps;
    } catch {
      if (!current()) return;
      group.incomplete = true;
    }
    changed();
  }

  function update(jobs: readonly SpeechJob[]) {
    const active = new Set<string>();
    for (const job of jobs) {
      const counts = job.transcription ?? (job.kind === "transcribe" ? job : undefined);
      for (const state of ["failed", "review"] as const) {
        const count = counts?.[state];
        if (!count) continue;
        const filter = { assetId: job.assetId, stream: job.stream, stage: "transcribe", state } as const;
        const key = JSON.stringify(filter);
        active.add(key);
        const previous = groups.get(key);
        if (previous?.count === count && previous.reviewed === job.reviewed) continue;
        const group = { filter, count, reviewed: job.reviewed, gaps: previous?.gaps ?? [], incomplete: false };
        groups.set(key, group);
        void read(key, group);
      }
    }
    for (const key of groups.keys()) {
      if (!active.has(key)) {
        groups.delete(key);
        changed();
      }
    }
  }

  function retry() {
    for (const [key, group] of groups) {
      if (!group.incomplete) continue;
      group.incomplete = false;
      void read(key, group);
    }
    changed();
  }

  function snapshot() {
    const values = [...groups.values()];
    // A chunk can change state while the previous group's refresh is pending.
    const unique = new Map<string, Gap>();
    for (const group of values) {
      for (const gap of group.gaps) unique.set(gap.id, gap);
    }
    return { gaps: [...unique.values()], incomplete: values.some(group => group.incomplete) };
  }

  return { update, retry, snapshot, clear: () => groups.clear() };
}

export type ClipOf = (id: string) => { start: number; end: number };

export function projectGaps(asrGaps: Gap[], issuePosition: SpeechIssueAccess["position"],
  visible: readonly string[], clipOf: ClipOf, time: (seconds: number) => string) {
  return asrGaps.flatMap((gap) => {
    const { filter, target, conflict } = gap;
    const position = issuePosition?.(filter, target);
    if (position === undefined) return [];
    const end = position + (target.endUs - target.startUs) / 1_000_000;
    const startAt = visible.findIndex((piece) => clipOf(piece).start < end && clipOf(piece).end > position);
    if (startAt >= 0 && !conflict) return [];
    const anchor = visible[startAt] ?? visible.find((piece) => clipOf(piece).start >= position);
    let last = startAt;
    while (last >= 0 && visible[last + 1] && clipOf(visible[last + 1]).start < end
      && clipOf(visible[last + 1]).end > position) last++;
    return [{ ...gap, anchor, endAnchor: visible[last], seam: startAt >= 0,
      position, label: `这段未转写 · ${time(position)}` }];
  }).sort((first, second) => first.position - second.position);
}
