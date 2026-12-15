import { useMemo, useRef, useState } from "react";
import type { ManuscriptClip } from "../../../shared/workspace";
import type { TextDeleteSlice } from "../../../shared/multitrack";
import { interval, sourceId } from "../document/article";

export function selectionSlices(ids: string[], textAt: (id: string) => string, slices: readonly TextDeleteSlice[]) {
  const all = slices.length ? [...slices] : ids.map(id => {
    const text = textAt(id);
    return { id, text, from: 0, to: text.length };
  });
  return { all, partial: all.filter(({ from, to, text }) => from !== 0 || to !== text.length) };
}

export function useTextSelection({ initialSelection, order, clipOf, deleted, removedWords, view, busy, onChange, onDismiss }: {
  initialSelection?: string[];
  order: string[];
  clipOf(id: string): ManuscriptClip;
  deleted: string[];
  removedWords?: ReadonlySet<string>;
  view: "source" | "edit";
  busy: boolean;
  onChange(id: string, keepPlayback: boolean): void;
  onDismiss(): void;
}) {
  const [selection, setSelection] = useState<string[]>(initialSelection ?? []);
  const [partialSlices, setPartialSlices] = useState<readonly TextDeleteSlice[]>([]);
  const coarseSelection = partialSlices.length > 0;
  const textSelection = useRef<TextDeleteSlice[]>([]);
  const anchor = useRef("restart");
  const chosen = useMemo(() => {
    if (selection.length <= 1) return selection.length && order.includes(selection[0]) ? selection : [];
    const ids = new Set(selection);
    return order.filter(id => ids.has(id));
  }, [order, selection]);
  const kept = chosen.filter((id) => !deleted.includes(id));
  const available = view === "source" ? chosen.filter((id) => !removedWords?.has(id)) : kept;
  const first = chosen[0];
  const last = chosen[chosen.length - 1];
  const active = first ? clipOf(first) : undefined;
  const risk = chosen.map(clipOf).find((clip) => clip.risk)?.risk;
  const canEdit = !coarseSelection && view === "edit" && chosen.length > 0 && !busy;

  function changeSelection(ids: string[], focusAnchor = ids[0], keepPlayback = false, slices: readonly TextDeleteSlice[] = []) {
    if (!ids.length) return;
    const { all, partial } = selectionSlices(ids, id => clipOf(id).text, slices);
    setSelection(ids);
    textSelection.current = all;
    setPartialSlices(partial);
    anchor.current = focusAnchor;
    onChange(ids[0], keepPlayback);
  }

  function dismissSelection() {
    setSelection([]);
    textSelection.current = [];
    setPartialSlices([]);
    onDismiss();
  }

  function selectRange(left: string, right: string, extend: boolean, keepPlayback: boolean, slices: readonly TextDeleteSlice[] = []) {
    const from = extend ? anchor.current : left;
    changeSelection(interval(order, [from], [right]), from, keepPlayback, extend ? [] : slices);
  }

  function afterEdit(ids: string[]) {
    setSelection(ids);
    if (ids.length) anchor.current = ids[0];
  }

  function availableSlices() {
    const allowed = new Set(available);
    return textSelection.current.filter(({ id }) => allowed.has(id));
  }

  function fullTextSelection() {
    return textSelection.current.every(({ from, to, text }) => from === 0 && to === text.length);
  }

  return {
    chosen, kept, available, first, last, active, risk, canEdit, coarseSelection, partialSlices,
    changeSelection, dismissSelection, selectRange, afterEdit, availableSlices, fullTextSelection,
    selectSources: () => setSelection(chosen.map(sourceId)),
    retain: (ids: string[]) => setSelection(selection.filter(id => ids.includes(id))),
  };
}

export type TextSelection = ReturnType<typeof useTextSelection>;
