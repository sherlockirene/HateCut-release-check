import type { Node } from "@tiptap/pm/model";

// PM keeps object identity for unaffected paragraphs. Keep local offsets
// inside those paragraphs: an insertion above them changes one offset per
// paragraph, not every character or selection in the remainder of the draft.
export class TranscriptPositions {
  private offsets = new Map<Node, number>();
  private readonly ids = new Map<Node, string[]>();
  private readonly pieces = new Map<string, { block: Node; from: number; to: number }>();

  update(doc: Node) {
    const offsets = new Map<Node, number>();
    doc.forEach((block, start) => offsets.set(block, start + 1));
    for (const [block, ids] of this.ids) {
      if (offsets.has(block)) continue;
      for (const id of ids) this.pieces.delete(id);
      this.ids.delete(block);
    }
    for (const block of offsets.keys()) {
      if (this.ids.has(block)) continue;
      const ids: string[] = [];
      block.descendants((node, from) => {
        const id = node.marks.find(({ type, attrs }) => type.name === "sourcePiece" && !attrs.trace)?.attrs.id;
        if (id) {
          this.pieces.set(id, { block, from, to: from + node.nodeSize });
          ids.push(id);
        }
      });
      this.ids.set(block, ids);
    }
    this.offsets = offsets;
  }

  has(id: string) { return this.pieces.has(id); }

  get(id: string) {
    const piece = this.pieces.get(id);
    if (!piece) return;
    const offset = this.offsets.get(piece.block)!;
    return { from: offset + piece.from, to: offset + piece.to };
  }
}
