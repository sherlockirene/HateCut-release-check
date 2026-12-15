import { sourceId } from "./article";

export type Place = (id: string) => { chapter: number; paragraph: string };
export type Grain = "chapter" | "paragraph" | "sentence" | "detail";

function unitKey(id: string, grain: Grain, place: Place) {
  if (grain === "chapter") return String(place(id).chapter);
  if (grain === "paragraph") return `${place(id).chapter}:${place(id).paragraph}`;
  if (grain === "sentence") {
    const key = sourceId(id);
    if (key === "lead" || key === "restart" || key === "repeat") return "opening";
    if (key === "people" || key === "nonhuman") return "people";
    return key;
  }
  return id;
}

export function unitAt(order: string[], id: string, grain: Grain, place: Place) {
  const at = order.indexOf(id);
  if (at < 0) return [];
  const key = unitKey(id, grain, place);
  let first = at;
  let last = at;
  while (first > 0 && unitKey(order[first - 1], grain, place) === key) first--;
  while (last < order.length - 1 && unitKey(order[last + 1], grain, place) === key) last++;
  return order.slice(first, last + 1);
}

export function runs(order: string[], grain: Grain, place: Place) {
  const result: string[][] = [];
  for (const id of order) {
    const last = result[result.length - 1];
    if (last && unitKey(last[0], grain, place) === unitKey(id, grain, place)) last.push(id);
    else result.push([id]);
  }
  return result;
}
