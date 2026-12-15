import type { AlignmentActivity } from "./alignmentRanges";

import type { AlignmentEvent } from "../../../shared/speechQueue";

export type { AlignmentEvent, SpeechEvent, TranscriptSaved } from "../../../shared/speechQueue";
export type ActiveAlignment = AlignmentActivity & { chunk: number };

export function updateActiveAlignments(active: ActiveAlignment[], event: AlignmentEvent): ActiveAlignment[] {
  const other = active.filter((item) => item.chunk !== event.chunk);
  return event.phase === "alignStarted" ? [...other, event] : other.length === active.length ? active : other;
}
