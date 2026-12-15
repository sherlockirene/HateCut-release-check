import { expect, test, vi } from "vitest";
import { editorLayoutKey, readEditorLayout, writeEditorLayout, type EditorLayout } from "./editorLayout";

test("编辑器布局默认折叠波形并恢复已保存的尺寸和状态", () => {
  const defaults = readEditorLayout();
  expect(defaults).toMatchObject({ libraryOpen: true, reviewOpen: false, showMarks: true, waveExpanded: false });
  const custom: EditorLayout = {
    libraryOpen: false, libraryWidth: 279, reviewOpen: true, reviewWidth: 302, reviewTab: "traces",
    showMarks: false, waveExpanded: true, waveHeight: 342, compactHeight: 112,
  };
  let value: string | null = null;
  const storage = { getItem: () => value, setItem: vi.fn((_, next: string) => { value = next; }) };
  writeEditorLayout(storage, custom);
  expect(storage.setItem).toHaveBeenCalledWith(editorLayoutKey, expect.any(String));
  expect(readEditorLayout(storage)).toEqual(custom);
});

test("存储不可用或内容不完整时，逐项回退到默认布局", () => {
  const defaults = readEditorLayout();
  const unavailable = {
    getItem() { throw new Error("不可读取"); },
    setItem() { throw new Error("不可写入"); },
  };
  expect(readEditorLayout(unavailable)).toEqual(defaults);
  expect(() => writeEditorLayout(unavailable, defaults)).not.toThrow();
  const invalid = { ...unavailable, getItem: () => '{"libraryWidth":0,"reviewTab":"bad","showMarks":false,"waveExpanded":"bad"}' };
  expect(readEditorLayout(invalid)).toMatchObject({ ...defaults, showMarks: false });
});

test("窄窗口为两栏保留最小宽度，隐藏核对功能时归还正文空间", async () => {
  const { readingLimits } = await import("./editorLayout");
  expect(readingLimits(520, true)).toEqual({ manuscriptMinimum: 148, libraryMaximum: 146, reviewMaximum: 220 });
  expect(readingLimits(520, false)).toMatchObject({ manuscriptMinimum: 230, libraryMaximum: 284 });
  expect(readingLimits(1200, true)).toEqual({ manuscriptMinimum: 230, libraryMaximum: 322, reviewMaximum: 420 });
});
