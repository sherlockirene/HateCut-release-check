import { renderToStaticMarkup } from "react-dom/server";
import { expect, test, vi } from "vitest";
import { useManuscriptMove } from "./useManuscriptMove";

function fixture(saved: boolean, complete = true) {
  const moveWords = vi.fn(async () => saved);
  const dismissSelection = vi.fn();
  const setNotice = vi.fn();
  const waveActions = { revision: 1, moveWords, busy: false };
  let move!: ReturnType<typeof useManuscriptMove>;
  function Probe() {
    move = useManuscriptMove({
      order: ["a", "b", "c"], groups: [{ id: 0, label: "章", start: 0 }],
      place: () => ({ chapter: 0, paragraph: "p" }), clipOf: id => ({ text: id }),
      selection: { first: "b", available: ["b"], fullTextSelection: () => complete, dismissSelection },
      documentRef: { current: null }, sourceTrack: { sequenceOnly: true }, waveActions,
      editing: false, setNotice, moveDraft: vi.fn(),
    });
    return null;
  }
  renderToStaticMarkup(<Probe />);
  return { move, moveWords, dismissSelection, waveActions, setNotice };
}

test("原地、过期和不完整选区拖放都不写入", () => {
  const { move, moveWords, waveActions, setNotice } = fixture(true);
  expect(move.surface.onSelectionDrag?.()).toBe(true);
  move.surface.onSelectionDrop({ id: "b", after: false, isBlock: false }, true);
  move.surface.onSelectionDrag?.();
  waveActions.revision++;
  move.surface.onSelectionDrop({ id: "a", after: false, isBlock: false }, true);
  expect(moveWords).not.toHaveBeenCalled();
  expect(setNotice).toHaveBeenCalledWith("工程已更新，请重新选择后拖动。");
  expect(fixture(true, false).move.surface.onSelectionDrag?.()).toBe(false);
});

test.each([true, false])("末尾落点仅保存成功才清除选区 %s", async saved => {
  const { move, moveWords, dismissSelection } = fixture(saved);
  move.surface.onSelectionDrag?.();
  move.surface.onSelectionDrop({ after: true, isBlock: false }, true);
  await Promise.resolve();
  expect(moveWords).toHaveBeenCalledWith(["b"], undefined, false);
  expect(dismissSelection).toHaveBeenCalledTimes(saved ? 1 : 0);
});
