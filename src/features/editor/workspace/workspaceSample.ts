import { waveFile } from "../../timeline/timeline";

// Original fiction for Storybook. A short melody marks each speaker, not synthesized speech.
const dialogue = [
  "你带来的这台机器人，为什么背着一把伞？",
  "它负责给花浇水，可它自己怕淋雨。",
  "工坊里没有屋顶吗？",
  "有。可第一天，它把喷头装反了。",
  "所以先给自己浇了个透？",
  "对，连着三次。后来它学会了一件事。",
  "嗯，那个，我想想，怎么说呢……",
  "每次开机先撑伞，再去找花盆。",
  "那花呢？现在总能喝上水了吧？",
  "能。昨天它还给仙人掌单独做了个小雨棚。",
];
const rate = 24000;
const stamp = (index: number) => `00:00:${String(index * 3).padStart(2, "0")},000`;

export function workspaceSample() {
  const seconds = dialogue.length * 3;
  const captions = dialogue.map((text, i) =>
    `${i + 1}\n${stamp(i)} --> ${stamp(i + 1)}\n${text}`).join("\n\n");
  const tracks = ["合并", "主持人", "嘉宾"].map((title, streamIndex) => {
    const samples = new Float32Array(seconds * rate);
    const peaks = Array<number>(960).fill(0);
    dialogue.forEach((text, i) => {
      const speaker = i % 2 + 1;
      if (streamIndex && streamIndex !== speaker) return;
      const step = Math.floor(2.8 * rate / text.length);
      for (let j = 0; j < text.length; j++) {
        if (/[，。？…]/.test(text[j])) continue;
        const hz = (speaker === 1 ? 330 : 220) * [1, 1.125, 1.25, 1.5][(i + j) % 4];
        for (let k = 0; k < step; k++) {
          const pos = i * 3 * rate + j * step + k;
          const envelope = Math.sin(Math.PI * k / step) ** 2;
          samples[pos] = 0.14 * envelope * Math.sin(2 * Math.PI * hz * k / rate);
          const bin = Math.floor(pos * peaks.length / samples.length);
          peaks[bin] = Math.max(peaks[bin], Math.abs(samples[pos]));
        }
      }
    });
    return { streamIndex, title, startUs: 0, durationUs: seconds * 1e6, peaks, audio: waveFile([samples], rate) };
  });
  return { tracks, captions, seconds };
}
