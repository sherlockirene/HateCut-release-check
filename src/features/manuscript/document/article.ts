export function sourceId(id: string) {
  return id.split("~", 1)[0];
}

export function interval(order: string[], left: string[], right: string[]) {
  const selected = new Set([...left, ...right]);
  const first = order.findIndex((id) => selected.has(id));
  if (first < 0) return [];
  let last = order.length - 1;
  while (!selected.has(order[last])) last--;
  return order.slice(first, last + 1);
}

export function contiguousMoveRange(indexes: ReadonlyMap<string, number>, ids: readonly string[]) {
  const first = indexes.get(ids[0]);
  if (first === undefined || ids.some((id, index) => indexes.get(id) !== first + index)) return undefined;
  return { first, last: first + ids.length - 1 };
}

export function changesMoveOrder(first: number, last: number, before: number) {
  return before < first || before > last + 1;
}

export function moveSelection(order: string[], selected: string[], before?: string) {
  const moved = order.filter((id) => selected.includes(id));
  if (!moved.length || (before !== undefined && (!order.includes(before) || moved.includes(before)))) {
    return order;
  }
  const rest = order.filter((id) => !moved.includes(id));
  const index = before === undefined ? rest.length : rest.indexOf(before);
  rest.splice(index, 0, ...moved);
  return rest.every((id, i) => id === order[i]) ? order : rest;
}

export function pasteSelection(order: string[], selected: string[], after: string, serial: number) {
  const copies = selected.map((id, i) => `${sourceId(id)}~${serial + i}`);
  const index = order.indexOf(after) + 1;
  return [...order.slice(0, index), ...copies, ...order.slice(index)];
}
