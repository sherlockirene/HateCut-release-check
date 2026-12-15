import { expect, test } from "vitest";
import { buildOutline, projectTrack } from "../../../shared/multitrack";

test("unpunctuated SRT groups adjacent cues and starts a paragraph after a pause", () => {
  const { workspace } = projectTrack(undefined, {
    words: [
      { id: "cue-1", text: "我们当时去了矿井", startUs: 0, endUs: 1_000_000 },
      { id: "cue-2", text: "里面特别安静", startUs: 1_100_000, endUs: 2_000_000 },
      { id: "cue-3", text: "后来我开始写这个故事", startUs: 3_200_000, endUs: 4_000_000 },
    ], marks: [], outline: [],
  });
  expect(workspace.order.map((id) => workspace.paragraphs.get(id))).toEqual(["track-word-0", "track-word-0", "track-word-2"]);
  expect(workspace.clipMap.get("track-word-1")).toMatchObject({ text: "里面特别安静", start: 1.1, end: 2 });
});

test("saved H1–H3 levels become a tree and a saved paragraph break remains in the body", () => {
  const { workspace } = projectTrack(undefined, {
    words: Array.from({ length: 5 }, (_, i) => ({ id: `w${i}`, text: `正文${i}`, startUs: i * 100, endUs: (i + 1) * 100 })),
    marks: [], outline: [], structure: [
      { wordId: "w0", kind: "heading", title: "开场", level: 1 },
      { wordId: "w1", kind: "heading", title: "经历", level: 2 },
      { wordId: "w2", kind: "heading", title: "矿井", level: 3 },
      { wordId: "w4", kind: "paragraph" },
    ],
  });
  expect(workspace.groups.map(({ label, level }) => [label, level])).toEqual([["开场", 1], ["经历", 2], ["矿井", 3]]);
  expect(buildOutline(workspace.groups)[0].children[0].children[0].label).toBe("矿井");
  expect(workspace.paragraphs.get("track-word-4")).toBe("track-word-4");
});

test("manuscript, headings and selection positions follow the reordered audio", () => {
  const { workspace, placements } = projectTrack(undefined, {
    words: [
      { id: "a", text: "甲", startUs: 0, endUs: 100_000 },
      { id: "b", text: "乙", startUs: 100_000, endUs: 200_000 },
      { id: "c", text: "丙", startUs: 200_000, endUs: 300_000 },
    ], marks: [], outline: [], structure: [{ wordId: "c", kind: "heading", level: 1, title: "第三节" }],
  }, {
    revision: 4, sampleRate: 48_000, sampleCount: 14_400,
    kept: [{ start: 9600, end: 14_400 }, { start: 0, end: 9600 }], mutes: [], canUndo: true, canRedo: false,
  });
  expect(workspace.order).toEqual(["track-word-2", "track-word-0", "track-word-1"]);
  expect(workspace.groups[0]).toMatchObject({ label: "第三节", start: 0 });
  expect(placements.get("track-word-1")).toEqual({ start: 200_000, end: 300_000, removed: false });
});
