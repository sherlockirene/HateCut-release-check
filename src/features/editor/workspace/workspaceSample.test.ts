import { expect, test } from "vitest";
import { makeImportedWorkspace, parseSrt } from "../../projects/import/importMedia";
import { duration, editSpans } from "../../timeline/timeline";
import { workspaceSample } from "./workspaceSample";

test("三轨虚构样稿：每句独立发声、合并轨一致、开场和预选剪口可编辑", () => {
  const { tracks, captions, seconds } = workspaceSample();
  const cues = parseSrt(captions, seconds);
  expect(cues).toHaveLength(10);
  expect(cues.filter(cue => cue.end <= 15)).toHaveLength(5);
  expect(tracks).toHaveLength(3);
  const samples = tracks.map(track => {
    expect(track.peaks).toHaveLength(960);
    expect(track.peaks.some(x => x > 0)).toBe(true);
    expect(new DataView(track.audio).getUint32(24, true)).toBe(24000);
    return new Int16Array(track.audio, 44);
  });
  for (const [index, cue] of cues.entries()) {
    const [mix, host, guest] = samples.map(pcm => pcm.subarray(cue.start * 24000, cue.end * 24000));
    expect(mix.some(sample => sample !== 0)).toBe(true);
    const [active, quiet] = index % 2 ? [guest, host] : [host, guest];
    expect(quiet.every(sample => sample === 0)).toBe(true);
    expect(mix.every((sample, i) => sample === active[i])).toBe(true);
  }
  const { order, clipMap } = makeImportedWorkspace(seconds, cues);
  const clips = [...clipMap.values()];
  const focus = clips.find(clip => clip.end > 18)!;
  expect(focus.text).toContain("嗯");
  expect(duration(editSpans(clips, { order, deleted: [focus.id] }))).toBe(27);
});
