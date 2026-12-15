import { expect, test } from "vitest";
import { sourceIntervalInSequence, mainTimelineRows, projectMainSequence, timelineInsertion, transcriptPlaybackAt, type MainSequenceDocument } from "./mainSequence";
import { buildOutline, type MediaAsset } from "./multitrack";

test("keeps H2 entries before the first H1 nested under an unassigned group", () => {
  const outline = buildOutline([
    { id: 0, label: "二级甲", start: 0, level: 2 },
    { id: 1, label: "二级乙", start: 2, level: 2 },
    { id: 2, label: "一级标题", start: 4, level: 1 },
  ]);
  expect(outline.map(({ label, children }) => [label, children.map((item) => item.level)]))
    .toEqual([["未归入一级标题", [2, 2]], ["一级标题", []]]);
});

test("projects repeated words as independently selectable occurrences in main-sequence order", () => {
  const document: MainSequenceDocument = {
    sequenceId: "main", revision: 3, canUndo: true, canRedo: false,
    timeline: { sampleRate: 48_000, sampleCount: 9_600, clips: [
      { id: "repeat", sourceId: "source", timelineStartFrame: 0, timelineEndFrame: 4800 },
      { id: "first", sourceId: "source", timelineStartFrame: 4800, timelineEndFrame: 9600 },
    ] },
    words: [
      { id: "repeat-word", clipId: "repeat", text: "你好", startFrame: 0, endFrame: 4800, partial: false },
      { id: "first-word", clipId: "first", text: "你好", startFrame: 4800, endFrame: 9600, partial: false },
    ],
  };
  const projection = projectMainSequence(document, []);
  expect(projection.order).toEqual(["repeat-word", "first-word"]);
  expect(projection.clipMap.get("first-word")).toMatchObject({ start: 0.1, end: 0.2 });
  expect(projectMainSequence({ ...document, words: document.words.slice(0, 1) }, []).order).toEqual(["repeat-word"]);
});

test("keeps a main-sequence paragraph boundary through adjacent clip changes", () => {
  const document: MainSequenceDocument = {
    sequenceId: "main", revision: 4, canUndo: true, canRedo: false,
    timeline: { sampleRate: 48_000, sampleCount: 9_600, clips: [
      { id: "a", sourceId: "source", timelineStartFrame: 0, timelineEndFrame: 4800 },
      { id: "b", sourceId: "source", timelineStartFrame: 4800, timelineEndFrame: 9600 },
    ] }, words: [
      { id: "a-word", clipId: "a", text: "开场", startFrame: 0, endFrame: 4800, partial: false },
      { id: "b-word", clipId: "b", text: "下一段", startFrame: 4800, endFrame: 9600, partial: false, paragraphStart: true },
    ],
  };
  const workspace = projectMainSequence(document, []);
  expect(workspace.groups).toHaveLength(1);
  expect(workspace.paragraphs.get("b-word")).toBe("b-word");
});

test("anchors CLI deletion and move traces in the body, including deletions at the end", () => {
  const document: MainSequenceDocument = {
    sequenceId: "main", revision: 4, canUndo: true, canRedo: false,
    timeline: { sampleRate: 48_000, sampleCount: 12_000, clips: [
      { id: "a", sourceId: "source", timelineStartFrame: 0, timelineEndFrame: 12_000 },
    ] },
    words: [
      { id: "first", clipId: "a", text: "开场", startFrame: 2400, endFrame: 4800, partial: false },
      { id: "second", clipId: "a", text: "调序后的句子", startFrame: 4800, endFrame: 9600, partial: false },
    ],
    editTraces: [
      { frame: 2400, kind: "delete", text: "删掉的起句" },
      { frame: 4800, kind: "move", text: "调序后的句子" },
      { frame: 9900, kind: "delete", text: "删掉的结尾" },
    ],
  };
  const workspace = projectMainSequence(document, []);
  expect(workspace.order).toEqual(["first", "second"]);
  expect(workspace.editTraces?.before.get("first")).toEqual([document.editTraces![0]]);
  expect(workspace.editTraces?.before.get("second")).toEqual([document.editTraces![1]]);
  expect(workspace.editTraces?.trailing).toEqual([document.editTraces![2]]);
});

test("snaps near a cut or text boundary using the zoomed pixel scale", () => {
  expect(timelineInsertion(49, 100, 1000, [0, 500, 1000], [])).toEqual({ frame: 500, snapped: true, risk: false });
  expect(timelineInsertion(49, 100, 1000, [0, 500, 1000], [{ startFrame: 450, endFrame: 550 }], true))
    .toEqual({ frame: 490, snapped: false, risk: true });
  expect(timelineInsertion(490, 1000, 1000, [0, 500, 1000], [])).toEqual({ frame: 490, snapped: false, risk: false });
  expect(timelineInsertion(29, 100, 0, [0], [])).toEqual({ frame: 0, snapped: true, risk: false });
});

test("shows synchronized lanes for placed assets and clips each track to its own clock", () => {
  const makeAsset = (id: string, streams: number[]): MediaAsset => ({
    id, path: id + ".mka", alignmentStatus: "pending", alignedStreams: [],
    media: { startUs: 0, durationUs: 1_000_000, primaryStreamIndex: 0, tracks: streams.map((streamIndex) => ({
      streamIndex, title: String(streamIndex), startUs: streamIndex === 1 ? 250_000 : 0, durationUs: streamIndex === 1 ? 500_000 : 1_000_000,
    })) },
  });
  const assets = [makeAsset("lower", [0, 1, 2]), makeAsset("upper", [0]), makeAsset("unused", [0])];
  const rows = mainTimelineRows({ sampleRate: 48000, sampleCount: 96000, clips: [
    { id: "lower-1", sourceId: "lower", sourceStartFrame: 0, sourceEndFrame: 48000, timelineStartFrame: 0, timelineEndFrame: 48000 },
    { id: "upper-1", sourceId: "upper", sourceStartFrame: 0, sourceEndFrame: 48000, timelineStartFrame: 48000, timelineEndFrame: 96000 },
  ] }, assets, { lower: { 0: [0.2, 0.8] }, upper: { 0: [0.5, 1] } });
  expect(rows.map((row) => row.id)).toEqual(["output", "lower:0", "lower:1", "lower:2", "upper:0"]);
  expect(rows[2].clips[0]).toMatchObject({ startFrame: 12000, endFrame: 36000 });
  expect(rows[0].clips.map((clip) => clip.startFrame)).toEqual([0, 48000]);
  expect(rows[0].peaks).toContain(0.8);
  expect(rows[0].peaks).toContain(1);
});

test("an explicit stream shows only that source lane while a linked clip shows all streams", () => {
  const asset: MediaAsset = {
    id: "lower", path: "lower.mkv", alignedStreams: [], alignmentStatus: "pending",
    media: { startUs: 0, durationUs: 1_000_000, primaryStreamIndex: 1, tracks: [1, 2, 3].map((streamIndex) => ({
      streamIndex, title: String(streamIndex), startUs: 0, durationUs: null,
    })) },
  };
  const clip = { id: "one", sourceId: "lower", timelineStartFrame: 0, timelineEndFrame: 48000, sourceStartFrame: 0, sourceEndFrame: 48000 };
  const geometry = { sampleRate: 48000, sampleCount: 48000 };
  expect(mainTimelineRows({ ...geometry, clips: [clip] }, [asset], {}).map((row) => row.id))
    .toEqual(["output", "lower:1", "lower:2", "lower:3"]);
  expect(mainTimelineRows({ ...geometry, clips: [{ ...clip, stream: 2 }] }, [asset], {}).map((row) => row.id))
    .toEqual(["output", "lower:2"]);
});

test("playhead follows half-open cue ranges and uses the next line only for seeking across silence", () => {
  const cues = [
    { id: "first", start: 1, end: 2 },
    { id: "second", start: 5, end: 7 },
    { id: "third", start: 7, end: 9 },
  ];
  const [first, next, last] = cues;
  const marked = [{ ...first, characterTimed: true }, { ...next, characterTimed: true }, last];
  expect(transcriptPlaybackAt(marked, 1.2, true)).toEqual({ id: first.id, kind: "character" });
  expect(transcriptPlaybackAt(marked, 3, true)).toEqual({ id: first.id, kind: "gap" });
  expect(transcriptPlaybackAt(marked, 6, true)).toEqual({ id: next.id, kind: "character" });
  expect(transcriptPlaybackAt(marked, 7, true)).toEqual({ id: last.id, kind: "cue" });
  expect(transcriptPlaybackAt(marked, 6, false)).toEqual({ id: next.id, kind: "located" });
  expect(transcriptPlaybackAt(marked, 3, false)).toEqual({ id: next.id, kind: "located" });
  expect(transcriptPlaybackAt(marked, 10, false)).toEqual({ id: last.id, kind: "cue" });
});

test("projects both ends of a move, including an original position after the last word", () => {
  const projection = projectMainSequence({
    sequenceId: "main", revision: 1, canUndo: true, canRedo: false,
    timeline: { sampleRate: 48000, sampleCount: 10, clips: [] },
    words: [{ id: "text", clipId: "clip", text: "移过来的句子", startFrame: 0, endFrame: 7, partial: false }],
    editTraces: [{ kind: "move", frame: 0, text: "移过来的句子", moveId: "move-1", fromFrame: 9, canRestore: true }],
  }, []);
  expect(projection.editTraces?.before.get("text")?.[0]).toMatchObject({ kind: "move", moveId: "move-1" });
  expect(projection.editTraces?.trailing[0]).toMatchObject({ kind: "move_origin", frame: 9, peerFrame: 0, moveId: "move-1" });
});

test("keeps a timeline insert out of the manuscript projection even before any words arrive", () => {
  const projection = projectMainSequence({
    sequenceId: "main", revision: 1, canUndo: true, canRedo: false, words: [],
    timeline: { sampleRate: 48000, sampleCount: 20, clips: [] },
    editTraces: [{ kind: "insert", frame: 0, text: "素材" }],
  }, []);
  expect(projection.editTraces?.trailing).toEqual([]);
});

test("locates a speech issue in the earliest retained occurrence after cuts and reordering", () => {
  const asset = { id: "source", media: { startUs: 500_000, tracks: [
    { streamIndex: 0 }, { streamIndex: 1, startUs: 700_000, durationUs: 800_000 },
  ] } } as MediaAsset;
  const timeline = { sampleRate: 1000, sampleCount: 1000, clips: [
    { id: "late", sourceId: "source", sourceStartFrame: 300, sourceEndFrame: 700, timelineStartFrame: 600, timelineEndFrame: 1000 },
    { id: "early", sourceId: "source", sourceStartFrame: 500, sourceEndFrame: 800, timelineStartFrame: 0, timelineEndFrame: 300 },
    { id: "other", sourceId: "source", stream: 0, sourceStartFrame: 200, sourceEndFrame: 300, timelineStartFrame: 300, timelineEndFrame: 400 },
  ] };
  expect(sourceIntervalInSequence(timeline, asset, 1, 400_000, 550_000)).toBe(0);
  expect(sourceIntervalInSequence(timeline, asset, 1, 250_000, 400_000)).toBe(0.6);
  expect(sourceIntervalInSequence(timeline, asset, 1, 200_000, 300_000)).toBeUndefined();
});
