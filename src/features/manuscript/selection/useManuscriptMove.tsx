import { useMemo, useRef, useState, type ClipboardEvent, type DragEvent, type RefObject } from "react";
import type { SourceTrack, WaveActions } from "../../../shared/multitrack";
import type { ManuscriptGroup } from "../../../shared/workspace";
import type { TextSelection } from "./useTextSelection";
import type { TranscriptDrop } from "../document/TranscriptSurface";
import { unitAt, type Grain, type Place } from "../document/manuscriptUnits";
import { changesMoveOrder, contiguousMoveRange, moveSelection } from "../document/article";

type MoveSelection = { ids: string[]; grain: Grain; revision?: number; first: number; last: number };

export function useManuscriptMove({ selection, order, groups, place, clipOf, sourceTrack, waveActions,
  editing, documentRef, setNotice, moveDraft }: {
  selection: Pick<TextSelection, "first" | "available" | "fullTextSelection" | "dismissSelection">;
  order: string[];
  groups: ManuscriptGroup[];
  place: Place;
  clipOf(id: string): { text: string };
  sourceTrack?: Pick<SourceTrack, "sequenceOnly">;
  waveActions?: Pick<WaveActions, "revision" | "busy" | "moveWords">;
  editing: boolean;
  documentRef: RefObject<HTMLDivElement | null>;
  setNotice(message: string): void;
  moveDraft(ids: string[], level: Grain, before?: string): void;
}) {
  const { first, available, fullTextSelection, dismissSelection } = selection;
  const [drop, setDrop] = useState("");
  const [draggingWords, setDraggingWords] = useState<readonly string[]>();
  const dragged = useRef<MoveSelection | null>(null);
  const [cutSelection, setCutSelection] = useState<MoveSelection>();
  const pastingCut = useRef(false);
  const orderIndex = useMemo(() => {
    let index: Map<string, number> | undefined;
    return () => index ??= new Map(order.map((id, i) => [id, i]));
  }, [order]);
  const canMove = editing || Boolean(waveActions?.moveWords && !waveActions.busy);

  function chapterIds(id: string) {
    const start = order.indexOf(id);
    if (start < 0) return [];
    const current = groups[place(id).chapter];
    const end = order.findIndex((key, index) => index > start && place(key).chapter !== current.id &&
      (groups[place(key).chapter].level ?? 1) <= (current.level ?? 1));
    return order.slice(start, end < 0 ? undefined : end);
  }

  function finishDrag() {
    dragged.current = null;
    setDraggingWords(undefined);
    setDrop("");
  }

  function moveIntent(ids: string[], grain: Grain): MoveSelection | undefined {
    if (!canMove) return;
    const range = contiguousMoveRange(orderIndex(), ids);
    if (range) return { ...range, ids, grain, revision: waveActions?.revision };
  }

  function cutMainSelection() {
    if (pastingCut.current || waveActions?.busy) return;
    const selected = fullTextSelection() && moveIntent(available, "detail");
    if (!selected) {
      setNotice("请选择连续的完整对齐文字后再剪切。");
      return;
    }
    setNotice("");
    setCutSelection(selected);
    window.getSelection()?.removeAllRanges();
  }

  async function pasteMainSelection() {
    if (!cutSelection || pastingCut.current || waveActions?.busy) return;
    if (cutSelection.revision !== waveActions?.revision) {
      setCutSelection(undefined);
      setNotice("工程已更新，请重新选择后剪切。");
      return;
    }
    const caret = window.getSelection();
    const node = caret?.focusNode;
    const element = node instanceof Element ? node : node?.parentElement;
    const focusPiece = caret?.isCollapsed ? element?.closest<HTMLElement>("[data-piece]") : undefined;
    const target = focusPiece && documentRef.current?.contains(focusPiece)
      ? focusPiece.dataset.piece ?? first : first;
    const atEnd = target === order[order.length - 1] && node?.nodeType === Node.TEXT_NODE &&
      focusPiece?.dataset.piece === target && caret?.focusOffset === node.textContent?.length;
    const before = atEnd ? undefined : target;
    if (!target || !validMove(cutSelection, before)) {
      setNotice("请将光标移到选区之外的有效位置再粘贴。");
      return;
    }
    pastingCut.current = true;
    try {
      if (await moveTo(cutSelection, before)) {
        setCutSelection(undefined);
        setNotice("");
      }
    } finally { pastingCut.current = false; }
  }

  function beginDrag(ids: string[], level: Grain) {
    const selection = moveIntent(ids, level);
    if (!selection) return false;
    setCutSelection(undefined);
    dragged.current = selection;
    setDraggingWords(ids);
    return true;
  }

  function startDrag(event: { preventDefault(): void; dataTransfer: DataTransfer | null }, ids: string[], level: Grain = "detail") {
    if (!event.dataTransfer || !beginDrag(ids, level)) {
      event.preventDefault();
      return;
    }
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("text/plain", ids.map((id) => clipOf(id).text).join(""));
  }

  function startSelectionDrag() {
    if (!fullTextSelection()) {
      setNotice("请选中完整的对齐文字后再拖动。");
      return false;
    }
    return beginDrag(available, "detail");
  }

  function validMove(drag: MoveSelection | null, before?: string) {
    const destination = before === undefined ? order.length : orderIndex().get(before);
    return drag && drag.revision === waveActions?.revision && destination !== undefined &&
      changesMoveOrder(drag.first, drag.last, destination);
  }

  function dragOver(event: DragEvent, key: string, before?: string) {
    if (!dragged.current) return;
    event.preventDefault();
    event.stopPropagation();
    const valid = validMove(dragged.current, before);
    event.dataTransfer.dropEffect = valid ? "move" : "none";
    setDrop(valid ? key : "");
  }

  function dropAt(event: DragEvent, before?: string) {
    if (!dragged.current) return;
    event.preventDefault();
    event.stopPropagation();
    applyDrop(before);
  }

  function resolveDrop(hit: TranscriptDrop, commit: boolean) {
    const { id, after, isBlock } = hit;
    const before = id === undefined || !after ? id : order[(orderIndex().get(id) ?? -1) + 1];
    if (commit) applyDrop(before);
    else setDrop(validMove(dragged.current, before) ? id === undefined ? "end" : isBlock ? id : id + (after ? ":after" : ":before") : "");
  }

  function applyDrop(before?: string) {
    const drag = dragged.current;
    if (!drag) return;
    const valid = validMove(drag, before);
    finishDrag();
    if (!valid) {
      if (drag.revision !== waveActions?.revision) setNotice("工程已更新，请重新选择后拖动。");
      return;
    }
    void moveTo(drag, before);
  }

  function moveTo({ ids, grain: level }: MoveSelection, before?: string) {
    if (sourceTrack && waveActions?.moveWords) {
      const levelByAnchor = new Map<string, number>();
      let previousChapter = -1;
      for (const id of order) {
        const chapter = place(id).chapter;
        const level = groups[chapter].level;
        if (chapter !== previousChapter && level) levelByAnchor.set(id, level);
        previousChapter = chapter;
      }
      let headingLevel = 0;
      for (const id of moveSelection(order, ids, before)) {
        const level = levelByAnchor.get(id);
        if (!level) continue;
        if (!sourceTrack.sequenceOnly && level > headingLevel + 1) { setNotice("该落点会跳过标题层级，请选择其他位置。"); return; }
        headingLevel = level;
      }
      const result = waveActions.moveWords(ids, before, level === "chapter");
      if (result) return result.then((saved) => { if (saved) dismissSelection(); return saved; });
      dismissSelection();
      return;
    }
    moveDraft(ids, level, before);
  }

  function cancelCut() {
    setCutSelection(undefined);
    setNotice("");
  }

  function capture(event: ClipboardEvent, cut: boolean) {
    if (!sourceTrack?.sequenceOnly || !(cut ? available.length : cutSelection) ||
        !(event.target instanceof Element) || !event.target.closest(".tiptap") ||
        event.target.closest("input, textarea, select")) return;
    event.preventDefault();
    event.stopPropagation();
    if (cut) cutMainSelection();
    else void pasteMainSelection();
  }

  function clearDrop() { setDrop(""); }
  function beforePiece(id: string, after: boolean) {
    return after ? order[(orderIndex().get(id) ?? -1) + 1] : id;
  }

  return {
    finishDrag,
    clearOutside() { if (dragged.current) clearDrop(); },
    dragging: Boolean(draggingWords),
    clipboard: {
      onCutCapture: (event: ClipboardEvent) => capture(event, true),
      onPasteCapture: (event: ClipboardEvent) => capture(event, false),
    },
    shortcuts: { cutSelection, pastingCut, cancelCut, cutMainSelection, pasteMainSelection },
    outline: { canMove, drop, chapterIds, startDrag, dragOver, dropAt, clearDrop, finishDrag },
    surface: {
      dragging: draggingWords ?? cutSelection?.ids,
      movable: canMove,
      dropIndicator: drop,
      onSelectionDrag: canMove && available.length > 0 ? startSelectionDrag : undefined,
      onSelectionDrop: resolveDrop,
      onSelectionDragOutside: clearDrop,
      onBlockDrag(event: globalThis.DragEvent, id: string, chapter: boolean) {
        const level = chapter ? "chapter" : "paragraph";
        startDrag(event, chapter && sourceTrack ? chapterIds(id) : unitAt(order, id, level, place), level);
      },
      onDragOver(event: DragEvent, id: string, after: boolean, isBlock: boolean) {
        dragOver(event, isBlock ? id : id + (after ? ":after" : ":before"), beforePiece(id, after));
      },
      onDrop(event: DragEvent, id: string, after: boolean) { dropAt(event, beforePiece(id, after)); },
      onDragEnd: finishDrag,
    },
    cutStatus: cutSelection && <div className="pending-delete-status">
      <span role="status">已暂存剪切 · 选择落点后按 ⌘V / Ctrl+V</span>
      <button type="button" disabled={waveActions?.busy} onClick={cancelCut}>取消剪切</button>
    </div>,
    endTarget: canMove && <div data-transcript-end-drop className={`end-drop ${drop === "end" ? "drop-before" : ""}`} onDragLeave={clearDrop}
      onDragOver={(event) => dragOver(event, "end")} onDrop={(event) => dropAt(event)} aria-hidden="true" />,
  };
}
