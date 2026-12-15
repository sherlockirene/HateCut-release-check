import { expect, test, vi } from "vitest";
import { makeImportedWorkspace, parseSrt } from "./importMedia";
import { editSpans } from "../../timeline/timeline";

test("SRT 使用原时间，并保留字幕之间和首尾的音频", () => {
  const cues = parseSrt("\uFEFF1\r\n00:00:01,000 --> 00:00:02,000\r\n第一句\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\n第二句", 5);
  const workspace = makeImportedWorkspace(5, cues);
  const clips = [...workspace.clipMap.values()];
  expect(cues).toEqual([{ start: 1, end: 2, text: "第一句" }, { start: 3, end: 4, text: "第二句" }]);
  expect(editSpans(clips, workspace.firstEdit)).toEqual([{ start: 0, end: 5 }]);
  expect(editSpans(clips, { ...workspace.firstEdit, deleted: ["cue-1"] })).toEqual([
    { start: 0, end: 1 }, { start: 2, end: 5 },
  ]);
});

test("只有音频时保留可播放的源素材，不生成可剪字幕", () => {
  const workspace = makeImportedWorkspace(12, []);
  expect([...workspace.clipMap.values()].every((clip) => clip.untranscribed)).toBe(true);
  expect(workspace.source.end).toBe(12);
});

test("SRT 时间错误时提供可修正的提示", () => {
  expect(() => parseSrt("1\n错误时间\n一句话", 5)).toThrow("第 1 条");
  expect(() => parseSrt("1\n00:00:00,000 --> 00:00:06,000\n一句话", 5)).toThrow("超出");
});

test("MKV 先提取音轨，再将音轨和原有 SRT 交给编辑器", async () => {
  const { readLocalMedia } = await import("./importMedia");
  const mkv = new File(["container"], "访谈.MKV");
  const wav = new Blob(["decoded-track"]);
  const extract = vi.fn(async () => wav);
  const decode = vi.fn(async () => ({ duration: 2 } as AudioBuffer));
  const srt = new File(["1\n00:00:00,100 --> 00:00:01,000\n这是一句。"], "访谈.srt");
  const imported = await readLocalMedia(mkv, srt, undefined, { extract, decode });
  expect(extract).toHaveBeenCalledWith(mkv);
  expect(decode).toHaveBeenCalledWith(wav);
  expect(imported.name).toBe(mkv.name);
  expect(imported.workspace.clipMap.get("cue-1")?.start).toBe(0.1);
  await readLocalMedia(mkv, srt, { workspace: imported.workspace, preparedAudio: wav }, { extract, decode });
  expect(extract).toHaveBeenCalledTimes(1);
});
