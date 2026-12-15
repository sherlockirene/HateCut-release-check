import type { SourceEmotion } from "../../../shared/workspace";

export const emotionLabels = {
  happy: "高兴", sad: "悲伤", angry: "愤怒", fearful: "恐惧",
  disgusted: "厌恶", surprised: "惊讶",
} as const;

export function groupEmotions(
  order: readonly string[],
  noteAt: (id: string) => SourceEmotion | undefined,
  deleted: ReadonlySet<string>,
) {
  const groups: { note: SourceEmotion; ids: string[] }[] = [];
  let active: (typeof groups)[number] | undefined;
  for (const id of order) {
    if (deleted.has(id)) continue;
    const note = noteAt(id);
    if (!note) {
      active = undefined;
      continue;
    }
    if (!active || active.note.id !== note.id || active.note.occurrence !== note.occurrence) {
      active = { note, ids: [] };
      groups.push(active);
    }
    active.ids.push(id);
  }
  return groups;
}
