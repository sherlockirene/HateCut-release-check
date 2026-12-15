import { renderToStaticMarkup } from "react-dom/server";
import { expect, test, vi } from "vitest";
import { useEditorPlayback } from "./useEditorPlayback";
import type { SourceTrack } from "../../shared/multitrack";

function fixture(sourceTrack?: SourceTrack) {
  const select = vi.fn();
  const play = vi.fn();
  const a = { id: "a", start: 2, end: 4, text: "甲", group: 0, characterTimed: true };
  const clips = [a, { ...a, id: "b", start: 4, end: 7 }, { ...a, id: "c", start: 7, end: 9 }];
  const edit = { order: ["a", "b", "c"], deleted: ["b"] };
  let result!: ReturnType<typeof useEditorPlayback>;
  function Probe() {
    result = useEditorPlayback({
      edit, order: edit.order, source: { start: 2, end: 9 }, initialEdit: edit, isActive: true,
      clipOf: id => clips.find(clip => clip.id === id)!, view: "edit", setNotice: vi.fn(),
      selection: { first: "a", active: a, chosen: ["a"], kept: ["a"], dismissSelection: vi.fn() },
      sourceTrack, startAtSource: 7.5, trackControl: sourceTrack ? undefined : {
        name: "录音", tracks: [], track: 0, position: 0, duration: 9, playing: false, error: "", play, seek() {}, select,
      },
    });
    return null;
  }
  renderToStaticMarkup(<Probe />);
  return { result, select };
}

test("删除中间片段后播放头与正文同步，切轨换算回源位置", () => {
  const { result, select } = fixture();
  expect(result.currentPosition).toBe(2.5);
  expect(result.total).toBe(4);
  expect(result.playbackCue?.id).toBe("c");
  result.selectTrack(1);
  expect(select).toHaveBeenCalledWith(1, 7.5);
});

test("旧版成片试听隐藏当前正文光标，原版与剪后试听走对应播放入口", () => {
  const play = vi.fn();
  const playSource = vi.fn();
  const { result } = fixture({ name: "录音", tracks: [], track: 0, duration: 9, position: 3, sequenceOnly: true,
    playing: true, error: "", play, playSource, seek() {}, select() {}, auditionVersion: { playing: 1, current: 2 } });
  expect(result.playbackCue).toBeUndefined();
  result.preview("original");
  expect(playSource).toHaveBeenCalledWith(2);
  result.preview("edited");
  expect(play).toHaveBeenCalledWith(2);
});
