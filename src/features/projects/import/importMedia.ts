import type { ManuscriptClip, Workspace } from "../../../shared/workspace";
import type { Span } from "../../timeline/timeline";
import { extractMkv } from "../../../platform/mkv";

type Cue = Span & { text: string };

const timestamp = "(\\d{2,}):([0-5]\\d):([0-5]\\d)[,.](\\d{3})";
const cueTiming = new RegExp(`^${timestamp}\\s*-->\\s*${timestamp}(?:\\s.*)?$`);
const seconds = (parts: string[]) => Number(parts[0]) * 3600 + Number(parts[1]) * 60 +
  Number(parts[2]) + Number(parts[3]) / 1000;

export function parseSrt(raw: string, duration: number): Cue[] {
  const normalized = raw.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n").trim();
  if (!normalized) throw new Error("字幕没有内容。请换一份 SRT 或移除字幕。");
  let priorEnd = 0;
  return normalized.split(/\n[ \t]*\n/).map((block, index) => {
    const lines = block.split("\n");
    if (/^\d+$/.test(lines[0].trim())) lines.shift();
    const timing = cueTiming.exec(lines.shift()?.trim() ?? "");
    const text = lines.join(" ").replace(/<\/?(?:i|b|u|font)(?:\s[^>]*)?>/gi, "").trim();
    const label = `字幕第 ${index + 1} 条`;
    if (!timing || !text) throw new Error(`${label}缺少有效的时间或文字。`);
    const start = seconds(timing.slice(1, 5));
    const end = seconds(timing.slice(5, 9));
    if (end <= start) throw new Error(`${label}的结束时间必须晚于开始时间。`);
    if (start < priorEnd) throw new Error(`${label}的时间与前一条重叠或顺序有误。`);
    if (end > duration + 0.001 || start >= duration) throw new Error(`${label}超出音频时长，请检查字幕与音频是否对应。`);
    priorEnd = end;
    return { start, end: Math.min(end, duration), text };
  });
}

export function makeImportedWorkspace(duration: number, cues: Cue[]): Workspace {
  const clips = new Map<string, ManuscriptClip>();
  const paragraphs = new Map<string, string>();
  let end = 0;
  cues.forEach((cue, index) => {
    if (cue.start > end) {
      const id = `gap-${index + 1}`;
      clips.set(id, { id, start: end, end: cue.start, text: "", group: 0, untranscribed: true });
      paragraphs.set(id, id);
    }
    const id = `cue-${index + 1}`;
    clips.set(id, { ...cue, id, group: 0 });
    paragraphs.set(id, `cue-${index - (index % 4) + 1}`);
    end = cue.end;
  });
  if (end < duration) {
    const id = "gap-end";
    clips.set(id, { id, start: end, end: duration, text: "", group: 0, untranscribed: true });
    paragraphs.set(id, id);
  }
  const order = [...clips.keys()];
  return {
    source: { start: 0, end: duration },
    groups: [{ id: 0, start: cues[0]?.start ?? 0, label: "导入文稿" }],
    order,
    firstEdit: { order, deleted: [] },
    clipMap: clips,
    paragraphs,
  };
}

export type ImportedMedia = {
  name: string;
  subtitleName?: string;
  buffer: AudioBuffer;
  workspace: Workspace;
  draft?: string;
  preparedAudio?: Blob;
};

export type MediaCache = { workspace?: Workspace; draft?: string; preparedAudio?: Blob };

async function decodeAudio(blob: Blob) {
  const decoder = new OfflineAudioContext(1, 1, 24000);
  return decoder.decodeAudioData(await blob.arrayBuffer());
}

export async function readLocalMedia(audio: File, text?: File, cache?: MediaCache,
  services = { extract: extractMkv, decode: decodeAudio }): Promise<ImportedMedia> {
  const isMkv = /\.mkv$/i.test(audio.name);
  const preparedAudio = isMkv ? cache?.preparedAudio ?? await services.extract(audio) : undefined;
  let buffer: AudioBuffer;
  try {
    buffer = await services.decode(preparedAudio ?? audio);
    if (!buffer.duration) throw new Error("Empty audio");
  } catch {
    throw new Error(isMkv
      ? "已提取 MKV 音轨，但无法载入试听。请清空该项目的缓存后重试，或先提取为 WAV。"
      : "无法读取这个音频。请检查文件，或换成 WAV、MP3、M4A 后重试。");
  }
  if (cache?.workspace) {
    return { name: audio.name, subtitleName: text?.name, buffer, workspace: cache.workspace, draft: cache.draft, preparedAudio };
  }
  const contents = text ? (await text.text()).replace(/^\uFEFF/, "").trim() : undefined;
  const isDraft = text?.name.toLowerCase().endsWith(".txt") ?? false;
  if (isDraft && !contents) throw new Error("文稿没有内容。请更换 TXT 或移除文稿。");
  const cues = contents !== undefined && !isDraft ? parseSrt(contents, buffer.duration) : [];
  return {
    name: audio.name,
    subtitleName: text?.name,
    buffer,
    workspace: makeImportedWorkspace(buffer.duration, cues),
    draft: isDraft ? contents : undefined,
    preparedAudio,
  };
}
