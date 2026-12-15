import type { KeyboardEvent } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, test, vi } from "vitest";
import { useEditorShortcuts } from "./useEditorShortcuts";

class Target extends EventTarget {
  constructor(private field: boolean) { super(); }
  closest(selector: string) { return this.field && selector.includes("input") ? this : null; }
}

afterEach(() => { vi.unstubAllGlobals(); });

test("输入框和输入法保留原生操作，正文快捷键可撤销、重做和取消暂存", () => {
  vi.stubGlobal("Element", Target);
  const travel = vi.fn();
  const cancelCut = vi.fn();
  const copy = vi.fn();
  let handle!: ReturnType<typeof useEditorShortcuts>;
  function Probe() {
    handle = useEditorShortcuts({}, {
      commands: { copy, canPaste: false, paste() {}, remove() {} },
      move: { cutSelection: { ids: ["a"], grain: "detail", first: 0, last: 0 }, pastingCut: { current: false },
        cancelCut, cutMainSelection() {}, async pasteMainSelection() {} },
      selection: { available: ["a"], canEdit: true }, documentRef: { current: null }, travel, revision: 3,
    });
    return null;
  }
  renderToStaticMarkup(<Probe />);
  const press = (key: string, field = false, isComposing = false, shiftKey = false) => {
    const preventDefault = vi.fn();
    handle({ key, target: new Target(field), nativeEvent: { isComposing }, metaKey: key !== "Escape",
      shiftKey, preventDefault } as unknown as KeyboardEvent);
    return preventDefault;
  };
  expect(press("x", true)).not.toHaveBeenCalled();
  expect(press("z", false, true)).not.toHaveBeenCalled();
  expect(press("v")).not.toHaveBeenCalled();
  expect(copy).not.toHaveBeenCalled();
  press("z");
  press("z", false, false, true);
  expect(travel.mock.calls).toEqual([[2], [4]]);
  press("Escape");
  expect(cancelCut).toHaveBeenCalledOnce();
});
