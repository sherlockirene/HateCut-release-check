import type { MainSequenceDocument } from "../../../shared/mainSequence";
import type { MediaAsset } from "../../../shared/multitrack";

import type { CueIssue, CueTarget } from "../../../shared/speechQueue";

export type { CueIssue, CueTarget } from "../../../shared/speechQueue";
export type CueAlignment = CueTarget & {
  state: "pending" | "aligning" | "review" | "paused" | "confirmed";
  reason: string;
};

function cueKey({ assetId, stream, cueId }: CueTarget) {
  return JSON.stringify([assetId, stream, cueId]);
}

export function speechTrackKey({ assetId, stream }: Pick<CueTarget, "assetId" | "stream">) {
  return JSON.stringify([assetId, stream]);
}

export function projectCueAlignment(
  document: MainSequenceDocument | undefined, assets: MediaAsset[], issues: readonly CueIssue[], active: ReadonlySet<string>, pausedTracks?: ReadonlySet<string>,
  pending = document?.words,
) {
  const result = new Map<string, CueAlignment>();
  if (!document) return result;
  const recorded = new Map(issues.map((item) => [cueKey(item), item]));
  const clips = new Map(document.timeline.clips.map((clip) => [clip.id, clip]));
  const primary = new Map(assets.map((asset) => [asset.id, asset.media.primaryStreamIndex]));
  for (const word of pending ?? []) {
    const clip = clips.get(word.clipId);
    if (word.characterTimed || !word.wordId || !clip) continue;
    const stream = clip.stream ?? primary.get(clip.sourceId);
    if (stream === undefined) continue;
    const target = { assetId: clip.sourceId, stream, cueId: word.wordId };
    const issue = recorded.get(cueKey(target));
    const state = active.has(word.id) ? "aligning"
      : issue?.state === "confirmed" ? "confirmed"
      : issue?.state === "cancelled" ? "paused" : issue ? "review"
        : pausedTracks?.has(speechTrackKey(target)) ? "paused" : "pending";
    const reason = state === "aligning" ? "正在为这句生成字级时间。"
      : state === "confirmed" ? "已核对，保留句级时间。"
      : state === "review" ? issue?.reason || "旧任务未记录原因。"
      : state === "paused" ? "已暂停对齐。目前只有句级时间。"
      : "目前只有句级时间。";
    result.set(word.id, { ...target, state, reason });
  }
  return result;
}

export function cueAlignmentSummary(cues: ReadonlyMap<string, CueAlignment>) {
  const counts = { pending: 0, aligning: 0, review: 0, paused: 0, confirmed: 0 };
  const unique = new Set<string>();
  let first: string | undefined;
  let firstReview: string | undefined;
  for (const [id, cue] of cues) {
    first ??= id;
    if (cue.state === "review") firstReview ??= id;
    const key = cueKey(cue);
    if (unique.has(key)) continue;
    unique.add(key);
    counts[cue.state]++;
  }
  return { ...counts, first: firstReview ?? first };
}
