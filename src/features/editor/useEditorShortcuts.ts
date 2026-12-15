import { useEffect, useRef, type KeyboardEvent, type RefObject } from "react";
import type { SourceTrack, WaveActions } from "../../shared/multitrack";
import type { TextSelection } from "../manuscript/selection/useTextSelection";
import type { useManuscriptMove } from "../manuscript/selection/useManuscriptMove";
import type { useDraftCommands } from "./useDraftCommands";

type Transport = { play?: () => void; mark?: (point: "start" | "end") => void };

export function useEditorShortcuts(transport: Transport, { commands, move, selection, waveActions,
  sourceTrack, documentRef, travel, revision }: {
  commands: Pick<ReturnType<typeof useDraftCommands>, "copy" | "paste" | "canPaste" | "remove">;
  move: ReturnType<typeof useManuscriptMove>["shortcuts"];
  selection: Pick<TextSelection, "available" | "canEdit">;
  waveActions?: WaveActions;
  sourceTrack?: SourceTrack;
  documentRef: RefObject<HTMLDivElement | null>;
  travel(index: number): void;
  revision: number;
}) {
  const transportKeys = useRef(transport);
  transportKeys.current = transport;
  useEffect(() => {
    function onTransportKey(event: globalThis.KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229 ||
          event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      const target = event.target;
      if (target instanceof Element && target.closest('select, textarea, input:not([type=range]), audio, video, [contenteditable]:not(.tiptap), [role="alertdialog"]')) return;
      const { play, mark } = transportKeys.current;
      const key = event.key.toLowerCase();
      if (mark && (key === "i" || key === "o")) {
        event.preventDefault();
        if (!event.repeat) mark(key === "i" ? "start" : "end");
      } else if (play && key === " " && !(target instanceof Element && target.closest("button, [data-move-id], [data-delete-id]"))) {
        event.preventDefault();
        if (!event.repeat) play();
      }
    }
    window.addEventListener("keydown", onTransportKey, true);
    return () => window.removeEventListener("keydown", onTransportKey, true);
  }, []);

  const { available, canEdit } = selection;
  const { copy, paste, canPaste, remove } = commands;
  const { cutSelection, pastingCut, cancelCut, cutMainSelection, pasteMainSelection } = move;
  return function handleKeys(event: KeyboardEvent) {
    if (event.altKey || event.nativeEvent.isComposing ||
        event.target instanceof Element && event.target.closest('input, textarea, select, [role="alertdialog"]')) return;
    const key = event.key.toLowerCase();
    if (key === "escape" && cutSelection && !pastingCut.current) {
      cancelCut();
      return;
    }
    if ((event.metaKey || event.ctrlKey) && !event.shiftKey && sourceTrack?.sequenceOnly &&
        documentRef.current?.contains(event.target as Node) &&
        (key === "x" && available.length || key === "v" && cutSelection)) {
      event.preventDefault();
      if (!event.repeat) {
        if (key === "x") cutMainSelection();
        else void pasteMainSelection();
      }
      return;
    }
    if (event.metaKey || event.ctrlKey) {
      if (key === "z") {
        event.preventDefault();
        if (waveActions) { if (!waveActions.busy) (event.shiftKey ? waveActions.redo : waveActions.undo)(); }
        else travel(revision + (event.shiftKey ? 1 : -1));
      } else if (key === "c" || key === "x" || key === "v") {
        if (key === "v" && !canPaste) return;
        if (key === "x" && !canEdit) return;
        if (key !== "v" && !available.length) return;
        event.preventDefault();
        if (key === "v") paste();
        else copy(key === "x");
      }
    } else if ((key === "backspace" || key === "delete") && (canEdit || (waveActions?.deleteText || waveActions?.deleteWords) && !waveActions?.busy && available.length)) {
      event.preventDefault();
      remove();
    }
  };
}
