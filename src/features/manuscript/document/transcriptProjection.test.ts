import { describe, expect, it } from "vitest";
import { Schema } from "@tiptap/pm/model";
import { Decoration } from "@tiptap/pm/view";
import { changedTranscriptBlocks } from "./transcriptProjection";
import { selectionDecoration } from "./transcriptDecorations";

const schema = new Schema({
  nodes: {
    doc: { content: "paragraph+" },
    paragraph: { content: "text*", attrs: { anchor: { default: null } } },
    text: {},
  },
});
const block = (anchor: string, text: string) => schema.node("paragraph", { anchor }, [schema.text(text)]);

describe("incremental playback manuscript projection", () => {
  it("keeps the middle paragraph when separate paragraphs change", () => {
    const middle = block("B", "保留这里的选区");
    const before = schema.node("doc", null, [block("A", "待对齐"), middle, block("C", "之前")]);
    const after = schema.node("doc", null, [block("A", "已对齐"), middle, block("C", "现在")]);
    const changes = changedTranscriptBlocks(before, after);
    expect(changes.map(({ from, to }) => [from, to])).toEqual([
      [before.child(0).nodeSize + middle.nodeSize, before.content.size], [0, before.child(0).nodeSize],
    ]);
    expect(changedTranscriptBlocks(after, after)).toEqual([]);
  });
});

it("paints just the selected text inside a sentence without changing the source range", () => {
  const text = "你后来换了赛道，有没有哪个环节是小车特别容易跑偏的？";
  const slice = { id: "cue", text, from: 2, to: 10 };
  const mark = selectionDecoration("cue", 17, text, slice, true);
  expect([mark?.from, mark?.to]).toEqual([19, 27]);
  expect(selectionDecoration("cue", 17, text + "。", slice, true)).toBeUndefined();
  expect(selectionDecoration("cue", 17, text, undefined, true)?.to).toBe(17 + text.length);
});

it("projects an insertion and removal between preserved outer paragraphs without rewriting them", () => {
  const first = block("first", "首段");
  const last = block("last", "尾段");
  const old = schema.node("doc", null, [first, block("removed", "被替换"), last]);
  const inserted = [block("new-1", "插入"), block("new-2", "再插一段")];
  const next = schema.node("doc", null, [first, ...inserted, last]);
  expect(changedTranscriptBlocks(old, next)).toEqual([{
    from: first.nodeSize, to: old.content.size - last.nodeSize,
    start: first.nodeSize, end: next.content.size - last.nodeSize,
  }]);
});

it("does not use a stale slice to select a different piece with the same text and keeps drag for whole pieces", () => {
  const slice = { id: "old", text: "同样", from: 0, to: 1 };
  expect(selectionDecoration("new", 2, "同样", slice, true)).toBeUndefined();
  expect(selectionDecoration("new", 2, "同样", undefined, true)).toEqual(Decoration.inline(2, 4, {
    class: "selected", "data-selected-id": "new", "data-drag-piece": "new",
  }));
});
