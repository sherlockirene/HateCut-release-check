import taxonomy from "../../../../docs/mark-taxonomy.json";
import { sourceId } from "../document/article";

export { taxonomy };

export type Mark = {
  id: string;
  type: string;
  origin: "agent" | "user";
  anchor: { scope: "source" | "sequence"; ids: string[] };
  note?: string;
};

export function contentIssue(type: string, note: string) {
  const definition = taxonomy.types.find((entry) => entry.code === type && entry.category === "content");
  if (!definition) return "请选择字典中的内容标记。";
  return definition.requiresNote && !note.trim() ? "请填写标记理由。" : "";
}

export function findMarks(marks: Mark[], order: string[], filter: { preset?: string; origin?: Mark["origin"] }) {
  const types = taxonomy.presets.find(({ code }) => code === filter.preset)?.types;
  return marks.flatMap((mark) => {
    if (filter.origin && filter.origin !== mark.origin || types && !types.includes(mark.type)) return [];
    const matches = new Set(mark.anchor.ids);
    const groups: { mark: Mark; ids: string[]; index: number }[] = [];
    order.forEach((id, index) => {
      if (!matches.has(mark.anchor.scope === "source" ? sourceId(id) : id)) return;
      const previous = groups[groups.length - 1];
      if (previous && previous.index + previous.ids.length === index) previous.ids.push(id);
      else groups.push({ mark, ids: [id], index });
    });
    return groups;
  }).sort((left, right) => left.index - right.index);
}
