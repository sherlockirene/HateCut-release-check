import { expect, it } from "vitest";
import { Schema } from "@tiptap/pm/model";
import { EditorState, TextSelection } from "@tiptap/pm/state";
import { changedTranscriptBlocks } from "./transcriptProjection";
import { TranscriptPositions } from "./transcriptPositions";

const schema = new Schema({
  nodes: {
    doc: { content: "paragraph+" },
    paragraph: { content: "text*", attrs: { anchor: { default: null } } },
    text: {},
  },
  marks: { sourcePiece: { attrs: { id: {}, trace: { default: false } } } },
});
const paragraph = (id: string, text: string) => schema.node("paragraph", { anchor: id }, [
  schema.text(text, [schema.mark("sourcePiece", { id })]),
]);

it("doesn't reindex retained paragraphs; offsets, selection and playback ranges survive disjoint edits", () => {
  const positions = new TranscriptPositions();
  const selected = paragraph("middle", "选中文本");
  const old = schema.node("doc", null, [paragraph("A", "待"), selected, paragraph("C", "尾")]);
  const next = schema.node("doc", null, [paragraph("A", "已经对齐！"), selected, paragraph("C", "尾部补全")]);
  positions.update(old);
  const middle = positions.get("middle")!;
  const state = EditorState.create({ doc: old, selection: TextSelection.create(old, middle.from + 1, middle.to - 1) });
  const tr = state.tr;
  for (const { from, to, start, end } of changedTranscriptBlocks(old, next)) {
    tr.replaceWith(from, to, next.content.cut(start, end));
  }
  positions.update(tr.doc);
  expect(tr.doc.child(1)).toBe(selected);
  expect(tr.doc.textBetween(tr.selection.from, tr.selection.to)).toBe("中文");
  expect(positions.get("middle")!.from).toBe(tr.selection.from - 1);
  const last = positions.get("C")!;
  expect(tr.doc.textBetween(last.from, last.to)).toBe("尾部补全");
  positions.update(old);
  expect(positions.get("middle")).toEqual(middle);
  positions.update(schema.node("doc", null, [selected]));
  expect(positions.has("C")).toBe(false);
  expect(positions.get("middle")!.from).toBe(1);
});
