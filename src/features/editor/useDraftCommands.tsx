import { useRef, useState } from "react";
import type { SourceTrack, WaveActions } from "../../shared/multitrack";
import type { TextSelection } from "../manuscript/selection/useTextSelection";
import type { Grain, Place } from "../manuscript/document/manuscriptUnits";
import { moveSelection, pasteSelection, sourceId } from "../manuscript/document/article";
import type { Draft } from "./sessions/liveSync";

export function useDraftCommands({ selection, view, edit, place, sourceTrack, waveActions, apply, setNotice }: {
  selection: TextSelection;
  view: "source" | "edit";
  edit: Draft;
  place: Place;
  sourceTrack?: SourceTrack;
  waveActions?: WaveActions;
  apply(next: Draft, message: string, ids?: string[]): Promise<void>;
  setNotice(message: string): void;
}) {
  const { chosen, available, last, coarseSelection, canEdit } = selection;
  const [clipboard, setClipboard] = useState<string[]>([]);
  const nextCopy = useRef(1);

  function remove() {
    if (waveActions?.deleteText && available.length && !waveActions.busy) {
      const slices = selection.availableSlices();
      if (slices.length) waveActions.deleteText(slices);
      return;
    }
    if (coarseSelection) return;
    if (sourceTrack && waveActions?.deleteWords && !waveActions.busy && available.length) {
      waveActions.deleteWords(available);
      return;
    }
    if (!canEdit || !available.length) return;
    apply({ ...edit, deleted: [...edit.deleted, ...available] }, "已删除选区");
  }

  function restore() {
    if (!canEdit) return;
    apply({ ...edit, deleted: edit.deleted.filter((id) => !chosen.includes(id)) }, "已恢复选区");
  }

  function copy(cut: boolean) {
    if (!available.length || (cut && coarseSelection)) return;
    setClipboard(available.map(sourceId));
    if (cut) remove();
    setNotice(cut ? "已剪切选区" : "已复制文字和对应音频");
  }

  function paste() {
    if (view !== "edit" || !clipboard.length) return;
    const after = last ?? edit.order[edit.order.length - 1];
    const start = edit.order.indexOf(after) + 1;
    for (const id of edit.order) {
      const serial = Number(id.split("~")[1] ?? 0);
      if (serial >= nextCopy.current) nextCopy.current = serial + 1;
    }
    const next = pasteSelection(edit.order, clipboard, after, nextCopy.current);
    nextCopy.current += clipboard.length;
    const pasted = next.slice(start, start + clipboard.length);
    const target = place(after);
    const placements = { ...edit.placements };
    for (const id of pasted) placements[id] = target;
    apply({ ...edit, order: next, placements }, "已粘贴到选区后", pasted);
  }

  function moveDraft(ids: string[], level: Grain, before?: string) {
    const next = moveSelection(edit.order, ids, before);
    if (next === edit.order) return;

    const placements = { ...edit.placements };
    const target = before ?? [...next].reverse().find((id) => !ids.includes(id));
    if (level !== "chapter" && target) {
      for (const id of ids) {
        placements[id] = {
          chapter: place(target).chapter,
          paragraph: level === "paragraph" ? place(id).paragraph : place(target).paragraph,
        };
      }
    }
    apply({ ...edit, order: next, placements, moved: [...new Set([...edit.moved, ...ids])] }, "已移动选区", ids);
  }

  const buttons = !sourceTrack && <>
    <button onClick={() => copy(true)} disabled={!canEdit || !available.length} title="剪切 (⌘X)">剪切</button>
    <button onClick={() => copy(false)} disabled={!available.length} title="复制 (⌘C)">复制</button>
    <button onClick={paste} disabled={view !== "edit" || !clipboard.length} title="粘贴到选区后 (⌘V)">粘贴</button>
    {chosen.some((id) => edit.deleted.includes(id)) && <button onClick={restore} disabled={!canEdit}>恢复</button>}
    <button className="delete" onClick={remove} disabled={!canEdit || !available.length} title="删除 (Delete)">删除</button>
  </>;
  return { remove, moveDraft, buttons, copy, paste, canPaste: view === "edit" && clipboard.length > 0 };
}
