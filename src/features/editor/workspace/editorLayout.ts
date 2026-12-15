export type EditorLayoutStorage = Pick<Storage, "getItem" | "setItem">;

export const editorLayoutKey = "podcast-editor-layout-v1";

export const localEditorLayout: EditorLayoutStorage = {
  getItem: (key) => window.localStorage.getItem(key),
  setItem: (key, value) => window.localStorage.setItem(key, value),
};

const defaults = {
  libraryOpen: true,
  libraryWidth: 224,
  reviewOpen: false,
  reviewWidth: 290,
  showMarks: true,
  waveExpanded: false,
  waveHeight: 218,
};

export type EditorLayout = typeof defaults & { compactHeight?: number; reviewTab?: "speech" | "traces" };

export function readEditorLayout(storage?: EditorLayoutStorage): EditorLayout {
  try {
    const saved = JSON.parse(storage?.getItem(editorLayoutKey) ?? "null");
    if (!saved || typeof saved !== "object") return defaults;
    const flag = (key: keyof EditorLayout, fallback: boolean) =>
      typeof saved[key] === "boolean" ? saved[key] as boolean : fallback;
    const size = (key: keyof EditorLayout) => {
      const value: unknown = saved[key];
      return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : undefined;
    };
    return {
      libraryOpen: flag("libraryOpen", defaults.libraryOpen),
      libraryWidth: size("libraryWidth") ?? defaults.libraryWidth,
      reviewOpen: flag("reviewOpen", defaults.reviewOpen),
      reviewWidth: size("reviewWidth") ?? defaults.reviewWidth,
      reviewTab: saved.reviewTab === "traces" || saved.reviewTab === "speech" ? saved.reviewTab : undefined,
      showMarks: flag("showMarks", defaults.showMarks),
      waveExpanded: flag("waveExpanded", defaults.waveExpanded),
      waveHeight: size("waveHeight") ?? defaults.waveHeight,
      compactHeight: size("compactHeight"),
    };
  } catch {
    return defaults;
  }
}

export function writeEditorLayout(storage: EditorLayoutStorage | undefined, layout: EditorLayout) {
  try { storage?.setItem(editorLayoutKey, JSON.stringify(layout)); }
  catch { /* Keep the current session usable if local storage is unavailable. */ }
}

export const libraryMinWidth = 146;
export const reviewMinWidth = 220;
const manuscriptMinWidth = 230;

export function readingLimits(readingWidth: number, canReview: boolean) {
  // Keep room for both sidebars and the two 3px separators at desktop window sizes.
  const panelSpace = readingWidth - 6;
  const reviewReserve = canReview ? reviewMinWidth : 0;
  const manuscriptMinimum = Math.min(manuscriptMinWidth, Math.max(0, panelSpace - libraryMinWidth - reviewReserve));
  const libraryMaximum = Math.min(322, Math.max(libraryMinWidth, panelSpace - manuscriptMinimum - reviewReserve));
  const reviewMaximum = Math.min(420, Math.max(reviewMinWidth, panelSpace - manuscriptMinimum - libraryMinWidth));
  return { manuscriptMinimum, libraryMaximum, reviewMaximum };
}
