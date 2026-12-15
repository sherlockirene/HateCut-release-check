import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import type { TranscriptPlaybackKind } from "../../../shared/mainSequence";
import type { PendingTextDelete, TextDeleteSlice } from "../../../shared/multitrack";
import type { SourceEmotion } from "../../../shared/workspace";
import { emotionLabels } from "../annotations/emotions";
import type { CueAlignment } from "../speech/cueAlignment";
import type { TranscriptPositions } from "./transcriptPositions";

export type TranscriptionGap = { id: string; anchor?: string; endAnchor?: string; seam: boolean; label: string };

type Highlights = {
  selected: readonly string[];
  partialSlices?: readonly TextDeleteSlice[];
  dragging?: readonly string[];
  dropIndicator: string;
  headingAnchor?: string;
  pendingDeletes?: readonly PendingTextDelete[];
  transcriptionGaps?: readonly TranscriptionGap[];
  emotionNotes?: ReadonlyMap<string, SourceEmotion>;
  onSelectionDrag?(): boolean;
};

export function selectionDecoration(id: string, pos: number, text: string, slice: TextDeleteSlice | undefined, draggable: boolean) {
  if (slice && (slice.text !== text || slice.id !== id)) return;
  return Decoration.inline(pos + (slice?.from ?? 0), pos + (slice?.to ?? text.length), {
    class: "selected", "data-selected-id": id,
    ...(draggable && !slice ? { "data-drag-piece": id } : {}),
  });
}

export function buildTranscriptHighlights(doc: ProseMirrorNode, positions: TranscriptPositions, props: Highlights,
  headingMount: HTMLElement | null, isNearby: ((index: number) => boolean) | undefined,
  actions: { cancelDelete(key: string): void; reviewGap(id: string): void }) {
  const selected = new Set(props.selected);
  const partial = new Map(props.partialSlices?.map(slice => [slice.id, slice]));
  const dragging = new Set(props.dragging);
  const supportsDrag = Boolean(props.onSelectionDrag);
  const decorations: Decoration[] = [];
  if (isNearby) doc.forEach((node, pos, i) => {
    if (isNearby(i)) {
      decorations.push(Decoration.node(pos, pos + node.nodeSize, { class: "live-near" }));
    }
  });
  let header = false;
  let headingPosition: number | undefined;
  const decorate = (node: ProseMirrorNode, pos: number) => {
    const id = node.marks.find(({ type, attrs }) => type.name === "sourcePiece" && !attrs.trace)?.attrs.id;
    const classes: string[] = [];
    if (selected.has(id) && node.text) {
      const mark = selectionDecoration(id, pos, node.text, partial.get(id), supportsDrag && !partial.size);
      if (mark) decorations.push(mark);
    }
    if (dragging.has(id)) classes.push("drag-source");
    if (props.dropIndicator === id + ":before") classes.push("inline-before");
    if (props.dropIndicator === id + ":after") classes.push("inline-after");
    if (id && classes.length > 0) {
      decorations.push(Decoration.inline(pos, pos + node.nodeSize, {
        class: classes.join(" "),
      }));
    }
    if (node.attrs.anchor && props.dropIndicator === node.attrs.anchor) {
      decorations.push(Decoration.node(pos, pos + node.nodeSize, { class: "drop-before" }));
    }
    if (headingMount && props.headingAnchor && node.type.name === "heading" && node.attrs.anchor === props.headingAnchor) {
      headingPosition = pos;
      header = true;
      decorations.push(Decoration.node(pos, pos + node.nodeSize, { class: "editing-heading" }));
    } else if (headingMount && !header && id && id === props.headingAnchor && headingPosition === undefined) {
      headingPosition = pos;
    }
  };
  if (props.dropIndicator || (headingMount && props.headingAnchor) || selected.size + dragging.size > 128) {
    // Block drop targets/headings and very large selections need document order.
    doc.descendants(decorate);
  } else if (selected.size || dragging.size) {
    for (const id of new Set([...selected, ...dragging])) {
      const at = positions.get(id);
      if (!at) continue; // Replaced cue, never paint a neighbour by numeric offset.
      const node = doc.nodeAt(at.from);
      if (node) decorate(node, at.from);
    }
  }
  if (headingMount && headingPosition !== undefined) decorations.push(Decoration.widget(headingPosition, headingMount, {
    side: -1, stopEvent: () => true, ignoreSelection: true,
  }));
  for (const pending of props.pendingDeletes ?? []) {
    for (const slice of pending.selection) {
      const range = positions.get(slice.id);
      if (!range || range.to - range.from !== slice.text.length) continue;
      decorations.push(Decoration.inline(range.from + slice.from, range.from + slice.to, { class: "pending-text-delete" }));
    }
    const position = positions.get(pending.anchor);
    if (!position) continue;
    decorations.push(Decoration.widget(position.to, () => {
      const marker = document.createElement("span");
      marker.className = "pending-delete-inline";
      const status = document.createElement("span");
      status.setAttribute("role", "status");
      status.textContent = pending.committing ? "正在保存删除" : "正在定位剪口";
      marker.append(status);
      if (!pending.committing) {
        const cancel = document.createElement("button");
        cancel.type = "button";
        cancel.textContent = "取消删除";
        cancel.addEventListener("click", () => actions.cancelDelete(pending.key));
        marker.append(cancel);
      }
      return marker;
    }, {
      key: pending.key + (pending.committing ? ":save" : ":prepare"),
      side: 1, stopEvent: () => true, ignoreSelection: true,
    }));
  }
  for (const gap of props.transcriptionGaps ?? []) {
    const start = gap.anchor ? positions.get(gap.anchor) : undefined;
    if (gap.seam && start) {
      const end = gap.endAnchor ? positions.get(gap.endAnchor) : undefined;
      const attrs = { class: "transcript-seam", "data-transcription-review": gap.id, title: "核对转写接缝" };
      decorations.push(Decoration.inline(start.from, start.to, {
        ...attrs, role: "button", tabindex: "0", "aria-label": "核对转写接缝",
      }));
      if (end && end.to > start.to) decorations.push(Decoration.inline(start.to, end.to, attrs));
      continue;
    }
    const position = gap.anchor ? start?.from : doc.content.size - 1;
    if (position === undefined || position < 1) continue;
    decorations.push(Decoration.widget(position, () => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "transcription-gap";
      button.textContent = gap.label;
      button.dataset.transcriptionReview = gap.id;
      button.addEventListener("click", () => actions.reviewGap(gap.id));
      return button;
    }, { key: gap.id + gap.label, side: -1, stopEvent: () => true, ignoreSelection: true }));
  }
  for (const [id, note] of props.emotionNotes ?? []) {
    const position = positions.get(id);
    if (!position) continue;
    decorations.push(Decoration.widget(position.to, () => {
      const label = document.createElement("span");
      label.className = "transcript-emotion";
      label.contentEditable = "false";
      label.textContent = `（${emotionLabels[note.emotion]}）`;
      label.title = `模型判断 · ${note.model}`;
      return label;
    }, { key: `emotion:${note.id}:${note.emotion}:${id}`, side: -1, ignoreSelection: true }));
  }
  return DecorationSet.create(doc, decorations);
}

export function buildTranscriptCueHighlights(doc: ProseMirrorNode, positions: TranscriptPositions,
  cues: ReadonlyMap<string, CueAlignment> | undefined) {
  const decorations: Decoration[] = [];
  for (const [id, cue] of cues ?? []) {
    const position = positions.get(id);
    if (!position) continue;
    decorations.push(Decoration.inline(position.from, position.to, {
      class: "alignment-cue", "data-align-cue": id, "data-alignment-state": cue.state,
      tabindex: "0",
    }));
  }
  return DecorationSet.create(doc, decorations);
}

export function buildTranscriptPlaybackHighlight(doc: ProseMirrorNode, positions: TranscriptPositions,
  playbackId: string | undefined, playbackKind: TranscriptPlaybackKind | undefined) {
  const position = playbackId ? positions.get(playbackId) : undefined;
  const decorations: Decoration[] = [];
  if (position && playbackKind) {
    if (playbackKind === "gap") {
      const marker = document.createElement("span");
      marker.dataset.playhead = playbackKind;
      marker.setAttribute("aria-hidden", "true");
      decorations.push(Decoration.widget(position.to, marker, {
        key: `${playbackId}:${playbackKind}`, side: -1, ignoreSelection: true,
      }));
    } else {
      decorations.push(Decoration.inline(position.from, position.to, { "data-playhead": playbackKind }));
    }
  }
  return DecorationSet.create(doc, decorations);
}
