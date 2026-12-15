import type { Editor } from "@tiptap/core";
import { TextSelection } from "@tiptap/pm/state";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { expect, fireEvent, waitFor, within } from "storybook/test";
import { useState } from "react";

import TranscriptSurface from "./TranscriptSurface";
import type { TranscriptBlock } from "./transcriptProjection";

const paragraph = (id: string, text: string): TranscriptBlock => ({
  id, pieces: [{ id, text, removed: false, moved: false }],
});

const blocks = [
  paragraph("leading", "上文"),
  paragraph("left", "开始选中文字"),
  paragraph("right", "结尾也被选中"),
  ...Array.from({ length: 22 }, (_, i) => paragraph("body-" + i, "合成文稿，仅用于验证编辑器行为。")),
  paragraph("play", "播放到这里"),
];

function LiveProjection() {
  const [active, setActive] = useState(blocks);
  const [playback, setPlayback] = useState<"character" | "gap">("character");
  const [seek, setSeek] = useState(0);
  const [range, setRange] = useState("");
  const [heading, setHeading] = useState("");
  const [seam, setSeam] = useState("");
  const [cancel, setCancel] = useState("");
  return <>
    <button type="button" onClick={() => setActive([
      paragraph("leading", "加长前文：晚到的转写"), ...blocks.slice(1, -1), paragraph("play", "播放到这里。"),
    ])}>交回后台转写</button>
    <button type="button" onClick={() => { setPlayback("gap"); setSeek(1); }}>跳听停顿</button>
    <button type="button" onClick={() => setActive([paragraph("next", "下一份文稿")])}>更换文稿</button>
    <output aria-label="选区">{range}</output>
    <output aria-label="标题位置">{heading}</output>
    <output aria-label="接缝">{seam}</output>
    <output aria-label="取消操作">{cancel}</output>
    <div className="editor-manuscript" style={{ height: 120, overflow: "auto" }}>
      <TranscriptSurface
        blocks={active} selected={["left"]} partialSlices={[{ id: "left", text: "开始选中文字", from: 2, to: 5 }]}
        dropIndicator="" movable={false} playbackId="play" playbackKind={playback} followPlayback timelineSeek={seek}
        onSuspendFollowing={() => {}} onRange={(_, __, ___, ____, slices) => setRange(slices?.map(
          ({ id, text, from, to }) => id + ":" + text.slice(from, to)).join("|") ?? "")}
        onChapter={() => {}} onHeadingAtCaret={(id, after) => setHeading(id + ":" + after)}
        cueAlignment={new Map([["right", { assetId: "synthetic", stream: 0, cueId: "right",
          state: "review", reason: "时间待核对" }]])}
        transcriptionGaps={[{ id: "synthetic-seam", anchor: "right", seam: true, label: "核对" }]}
        onTranscriptionGap={setSeam}
        pendingDeletes={cancel ? [] : [{ key: "synthetic-delete", anchor: "right", text: "结", committing: false,
          selection: [{ id: "right", text: "结尾也被选中", from: 0, to: 1 }] }]}
        onCancelDelete={setCancel}
        onBlockDrag={() => {}} onSelectionDrop={() => {}} onSelectionDragOutside={() => {}}
        onDragOver={() => {}} onDrop={() => {}} onDragEnd={() => {}}
      />
    </div>
  </>;
}

const meta = { title: "编辑器/文稿实时更新", component: LiveProjection } satisfies Meta<typeof LiveProjection>;
export default meta;

export const ProjectionWhileSelecting: StoryObj<typeof meta> = {
  name: "后台增量、跨段选区和跳听",
  play: async ({ canvasElement }) => {
    const canvas = within(canvasElement);
    const pane = canvasElement.querySelector<HTMLDivElement>(".editor-manuscript")!;
    const dom = await waitFor(() => {
      const element = canvas.getByRole("textbox", { name: "文稿编辑区" }) as HTMLElement & { editor?: Editor };
      expect(element.querySelector('[data-piece="right"]')).not.toBeNull();
      return element;
    });
    const editor = dom.editor!;
    const paragraphFor = (id: string) => dom.querySelector(`[data-anchor="${id}"]`);
    const oldLeft = paragraphFor("left");
    const oldRight = paragraphFor("right");
    const leadEnd = editor.state.doc.child(0).nodeSize;
    const leftStart = leadEnd + 1;
    const rightStart = leadEnd + editor.state.doc.child(1).nodeSize + 1;
    editor.view.dispatch(editor.state.tr.setSelection(TextSelection.create(editor.state.doc, rightStart + 2, leftStart + 2)));
    const selectedText = () => editor.state.doc.textBetween(editor.state.selection.from, editor.state.selection.to, "|");
    expect(selectedText()).toBe("选中文字|结尾");

    await fireEvent.click(canvas.getByRole("button", { name: "交回后台转写" }));
    await waitFor(() => expect(paragraphFor("leading")).toHaveTextContent("加长前文：晚到的转写"));
    expect(paragraphFor("left")).toBe(oldLeft);
    expect(paragraphFor("right")).toBe(oldRight);
    expect(selectedText()).toBe("选中文字|结尾");
    expect(editor.state.selection.anchor).toBeGreaterThan(editor.state.selection.head);
    expect(oldLeft?.querySelector(".selected")).toHaveTextContent("选中文");
    editor.view.focus();
    await fireEvent.mouseUp(dom);
    await waitFor(() => expect(canvas.getByLabelText("选区")).toHaveTextContent("left:选中文字|right:结尾"));
    expect(oldRight?.querySelector("[data-align-cue]")).toHaveAttribute("data-alignment-state", "review");

    await fireEvent.keyDown(dom, { key: "z", metaKey: true });
    expect(paragraphFor("leading")).toHaveTextContent("加长前文：晚到的转写");
    editor.view.dispatch(editor.state.tr.setSelection(TextSelection.create(editor.state.doc, editor.state.selection.head)));
    await fireEvent.keyDown(dom, { key: "Enter", isComposing: true, keyCode: 229 });
    expect(canvas.getByLabelText("标题位置")).toBeEmptyDOMElement();
    await fireEvent.keyDown(dom, { key: "Enter" });
    await waitFor(() => expect(canvas.getByLabelText("标题位置")).toHaveTextContent("left:true"));

    await fireEvent.click(canvas.getByRole("button", { name: "取消删除" }));
    await waitFor(() => expect(canvas.getByLabelText("取消操作")).toHaveTextContent("synthetic-delete"));
    await fireEvent.keyDown(canvas.getByRole("button", { name: "核对转写接缝" }), { key: "Enter" });
    await waitFor(() => expect(canvas.getByLabelText("接缝")).toHaveTextContent("synthetic-seam"));

    await fireEvent.click(canvas.getByRole("button", { name: "跳听停顿" }));
    await waitFor(() => {
      expect(dom.querySelector('[data-playhead="gap"]')).toHaveAttribute("aria-hidden", "true");
      expect(dom.querySelector('[data-playhead="character"]')).toBeNull();
      expect(pane.scrollTop).toBeGreaterThan(0);
    });
    await fireEvent.click(canvas.getByRole("button", { name: "更换文稿" }));
    await waitFor(() => expect(dom).toHaveTextContent("下一份文稿"));
    expect(paragraphFor("left")).toBeNull();
    expect(dom.querySelector("[data-playhead], .selected, [data-align-cue], .transcript-seam")).toBeNull();
  },
};
