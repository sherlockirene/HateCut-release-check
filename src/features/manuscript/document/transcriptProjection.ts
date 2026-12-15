import { Extension, Mark, type JSONContent } from "@tiptap/core";
import type { Node as ProseMirrorNode, Schema } from "@tiptap/pm/model";
import { Plugin, PluginKey, TextSelection, type EditorState } from "@tiptap/pm/state";
import { DecorationSet } from "@tiptap/pm/view";
import type { MainSequenceTrace } from "../../../shared/workspace";
import type { SelectedMove } from "../traces/MoveTraceLink";
import type { TranscriptPositions } from "./transcriptPositions";

export type TranscriptBlock = {
  id: string;
  heading?: string;
  level?: 1 | 2 | 3;
  timestamp?: string;
  pieces?: { id: string; text: string; removed: boolean; moved: boolean; risk?: string; label?: string; cut?: string; trace?: MainSequenceTrace["kind"]; traceId?: string; move?: SelectedMove; deletion?: { id: string; canRestore: boolean } }[];
};

export const TranscriptPiece = Mark.create({
  name: "sourcePiece",
  inclusive: false,
  addAttributes() {
    return {
      id: { rendered: false },
      removed: { default: false, rendered: false },
      moved: { default: false, rendered: false },
      risk: { default: null, rendered: false },
      label: { default: null, rendered: false },
      cut: { default: null, rendered: false },
      trace: { default: null, rendered: false },
      traceId: { default: null, rendered: false },
      move: { default: null, rendered: false },
      deletion: { default: null, rendered: false },
    };
  },
  renderHTML({ mark }) {
    const { id, removed, moved, risk, label, cut, trace, traceId, move, deletion } = mark.attrs;
    const attributes = {
      "data-piece": trace ? undefined : id,
      "data-edit-trace": trace,
      "data-trace-id": traceId,
      "data-move-id": move?.id,
      "data-move-end": move?.end,
      "data-delete-id": deletion?.id,
      "data-delete-can-restore": deletion ? String(deletion.canRestore) : undefined,
      role: traceId || move || deletion ? "button" : undefined,
      tabindex: traceId || move || deletion ? "0" : undefined,
      "aria-pressed": move ? "false" : undefined,
      "data-label": label,
      "data-cut": cut,
      class: ["piece", removed && "removed", moved && "moved", risk && "risky", label && "tagged"].filter(Boolean).join(" "),
      title: [cut, label, risk].filter(Boolean).join("，") || undefined,
    };
    return ["span", attributes, removed ? ["del", 0] : 0];
  },
});

export const highlights = new PluginKey<DecorationSet>("transcriptHighlights");
export const cueAlignmentHighlight = new PluginKey<DecorationSet>("cueAlignment");
export const playbackHighlight = new PluginKey<DecorationSet>("transcriptPlayback");

export const TranscriptProjection = Extension.create({
  name: "transcriptProjection",
  addGlobalAttributes() {
    return [{
      types: ["heading", "paragraph"],
      attributes: {
        anchor: { default: null, renderHTML: (attrs) => ({ "data-anchor": attrs.anchor }) },
        timestamp: { default: null, renderHTML: (attrs) => ({ "data-time": attrs.timestamp }) },
      },
    }];
  },
  addProseMirrorPlugins() {
    return [new Plugin({
      key: highlights,
      filterTransaction: (transaction) => !transaction.docChanged || transaction.getMeta("transcriptProjection") === true,
      state: {
        init: () => DecorationSet.empty,
        apply(transaction, decorations) {
          return transaction.getMeta(highlights) ?? decorations.map(transaction.mapping, transaction.doc);
        },
      },
      props: { decorations: (state) => highlights.getState(state) },
    }), new Plugin({
      key: cueAlignmentHighlight,
      state: {
        init: () => DecorationSet.empty,
        apply(transaction, decorations) {
          return transaction.getMeta(cueAlignmentHighlight) ?? decorations.map(transaction.mapping, transaction.doc);
        },
      },
      props: { decorations: (state) => cueAlignmentHighlight.getState(state) },
    }), new Plugin({
      key: playbackHighlight,
      state: {
        init: () => DecorationSet.empty,
        apply(transaction, decorations) {
          return transaction.getMeta(playbackHighlight) ?? decorations.map(transaction.mapping, transaction.doc);
        },
      },
      props: { decorations: (state) => playbackHighlight.getState(state) },
    })];
  },
});

function blockContent(block: TranscriptBlock): JSONContent {
  return block.heading ? {
    type: "heading", attrs: { level: block.level ?? 2, anchor: block.id, timestamp: block.timestamp },
    content: [{ type: "text", text: block.heading }],
  } : {
    type: "paragraph", attrs: { anchor: block.id }, content: block.pieces?.map((piece) => ({
      type: "text", text: piece.text, marks: [{ type: "sourcePiece", attrs: piece }],
    })),
  };
}

function sameBlock(left: TranscriptBlock, right: TranscriptBlock) {
  if (left === right) return true;
  if (left.heading !== right.heading || left.level !== right.level || left.timestamp !== right.timestamp ||
      left.pieces?.length !== right.pieces?.length) return false;
  return left.pieces?.every((a, index) => {
    const b = right.pieces![index];
    return a.id === b.id && a.text === b.text && a.removed === b.removed && a.moved === b.moved &&
      a.risk === b.risk && a.label === b.label && a.cut === b.cut && a.trace === b.trace && a.traceId === b.traceId &&
      a.move?.id === b.move?.id && a.move?.end === b.move?.end && a.move?.canRestore === b.move?.canRestore &&
      a.deletion?.id === b.deletion?.id && a.deletion?.canRestore === b.deletion?.canRestore;
  }) ?? true;
}

export type ProjectedTranscriptBlock = { block: TranscriptBlock; node: ProseMirrorNode };

export function projectTranscript(blocks: readonly TranscriptBlock[], schema: Schema,
  previousNodes: ReadonlyMap<string, ProjectedTranscriptBlock>) {
  const records = new Map<string, ProjectedTranscriptBlock>();
  const children = blocks.map((block) => {
    const key = (block.heading ? "heading:" : "paragraph:") + block.id;
    const previous = previousNodes.get(key);
    const node = previous && previous.node.type.schema === schema && sameBlock(previous.block, block)
      ? previous.node : schema.nodeFromJSON(blockContent(block));
    records.set(key, { block, node });
    return node;
  });
  const next = schema.topNodeType.create(null, children.length ? children : [
    schema.nodes.paragraph.create(null, schema.text("还没有文稿。")),
  ]);
  return { next, records };
}

export function changedTranscriptBlocks(before: ProseMirrorNode, next: ProseMirrorNode) {
  if (before.eq(next)) return [];
  if (before.childCount === next.childCount) {
    const changes: { from: number; to: number; start: number; end: number }[] = [];
    let from = 0;
    let start = 0;
    for (let i = 0; i < before.childCount; i++) {
      const old = before.child(i);
      const block = next.child(i);
      if (old.attrs.anchor !== block.attrs.anchor) break;
      if (!old.eq(block)) changes.push({ from, to: from + old.nodeSize, start, end: start + block.nodeSize });
      from += old.nodeSize;
      start += block.nodeSize;
      if (i === before.childCount - 1) return changes.reverse();
    }
  }
  let prefix = 0;
  let from = 0;
  while (prefix < Math.min(before.childCount, next.childCount) && before.child(prefix).eq(next.child(prefix))) {
    from += before.child(prefix++).nodeSize;
  }
  let suffix = 0;
  let to = before.content.size;
  let end = next.content.size;
  while (prefix + suffix < Math.min(before.childCount, next.childCount)) {
    const previous = before.child(before.childCount - suffix - 1);
    const block = next.child(next.childCount - suffix - 1);
    if (!previous.eq(block)) break;
    to -= previous.nodeSize;
    end -= block.nodeSize;
    suffix++;
  }
  return [{ from, to, start: from, end }];
}

export function reconcileTranscriptProjection(state: EditorState, next: ProseMirrorNode, index: TranscriptPositions) {
  const changes = changedTranscriptBlocks(state.doc, next);
  if (!changes.length) return;
  const positionAnchor = (position: number) => {
    const resolved = state.doc.resolve(position);
    for (const node of [resolved.nodeAfter, resolved.nodeBefore]) {
      const id = node?.marks.find(({ type, attrs }) => type.name === "sourcePiece" && !attrs.trace)?.attrs.id;
      const location = id ? index.get(id) : undefined;
      if (location) return { id, offset: position - location.from };
    }
    return undefined;
  };
  const selection = state.selection;
  const anchor = positionAnchor(selection.anchor);
  const head = positionAnchor(selection.head);
  const transaction = state.tr.setMeta("transcriptProjection", true)
    .setMeta("preventUpdate", true).setMeta("addToHistory", false);
  for (const { from, to, start, end } of changes) transaction.replaceWith(from, to, next.content.cut(start, end));
  index.update(transaction.doc);
  const resolveAnchor = (point: typeof anchor, fallback: number) => {
    const range = point && index.get(point.id);
    return range ? Math.max(range.from, Math.min(range.to, range.from + point.offset)) : fallback;
  };
  if (selection instanceof TextSelection && (anchor && index.has(anchor.id) || head && index.has(head.id))) {
    const fallback = transaction.selection;
    transaction.setSelection(TextSelection.between(
      transaction.doc.resolve(resolveAnchor(anchor, fallback.anchor)),
      transaction.doc.resolve(resolveAnchor(head, fallback.head)),
    ));
  }
  return transaction;
}
