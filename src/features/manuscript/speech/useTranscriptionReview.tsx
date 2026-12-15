import { useEffect, useMemo, useReducer, useState, type RefObject } from "react";
import type { SpeechIssueAccess, SpeechIssueFilter, SpeechIssueTarget } from "./SpeechIssues";
import { createReviewReader, projectGaps, type ClipOf } from "./transcriptionReview";
import type { SpeechJob } from "./useSpeechJobs";
import { SpeechReviewForm } from "./SpeechReviewForm";
import { SpeechReviewPopover } from "./SpeechReviewPopover";

export function useTranscriptionReview({ jobs, issueAccess, visible, clipOf, time, reviewHost, documentRef,
  dismissSelection, locateReview }: {
  jobs?: readonly SpeechJob[];
  issueAccess?: SpeechIssueAccess;
  visible: readonly string[];
  clipOf: ClipOf;
  time: (seconds: number) => string;
  reviewHost: HTMLElement | null;
  documentRef: RefObject<HTMLElement | null>;
  dismissSelection(): void;
  locateReview: SpeechIssueAccess["locate"];
}) {
  const [inlineReview, setInlineReview] = useState<string>();
  const [version, refresh] = useReducer((value: number) => value + 1, 0);
  const load = issueAccess?.load;
  const reader = useMemo(() => load && createReviewReader(load, refresh), [load]);
  useEffect(() => () => reader?.clear(), [reader]);
  useEffect(() => { reader?.update(jobs ?? []); }, [reader, jobs]);
  const snapshot = useMemo(() => reader?.snapshot(), [reader, version]);
  const issuePosition = issueAccess?.position;
  const transcriptionGaps = useMemo(() => projectGaps(snapshot?.gaps ?? [], issuePosition, visible, clipOf, time),
    [snapshot, issuePosition, visible, clipOf, time]);
  const inlineReviewIndex = transcriptionGaps.findIndex(({ id }) => id === inlineReview);
  const inlineIssue = transcriptionGaps[inlineReviewIndex];

  function reviewAnchor(filter: SpeechIssueFilter, target: SpeechIssueTarget) {
    const match = transcriptionGaps.find((gap) => gap.filter.assetId === filter.assetId &&
      gap.filter.stream === filter.stream && gap.target.startUs === target.startUs &&
      gap.target.endUs === target.endUs && filter.stage === "transcribe");
    if (match) {
      const mark = reviewHost?.parentElement?.querySelector<HTMLElement>(`[data-transcription-review="${CSS.escape(match.id)}"]`);
      if (mark) return mark;
    }
    const position = issuePosition?.(filter, target);
    if (position === undefined) return null;
    const end = position + (target.endUs - target.startUs) / 1_000_000;
    const piece = visible.find((id) => clipOf(id).start < end && clipOf(id).end > position);
    return piece ? documentRef.current?.querySelector<HTMLElement>(`[data-piece="${CSS.escape(piece)}"]`) ?? null : null;
  }

  function closeInlineReview() {
    issueAccess?.stopListening?.();
    setInlineReview(undefined);
  }

  function openInlineReview(id: string, relocate = false) {
    const issue = transcriptionGaps.find((gap) => gap.id === id);
    if (!issue || !issueAccess?.detail || !issueAccess.resolve) return;
    issueAccess.stopListening?.();
    dismissSelection();
    if (relocate) locateReview(issue.filter, issue.target);
    setInlineReview(id);
  }

  const popover = reviewHost && inlineIssue && issueAccess && <SpeechReviewPopover key={inlineIssue.id} host={reviewHost}
    anchor={() => reviewAnchor(inlineIssue.filter, inlineIssue.target)} close={closeInlineReview}>
    <SpeechReviewForm reviewKey={{ chunkId: inlineIssue.chunkId, cueId: inlineIssue.target.cueId }}
      access={issueAccess} filter={inlineIssue.filter} close={closeInlineReview}
      previous={inlineReviewIndex > 0 ? () => openInlineReview(transcriptionGaps[inlineReviewIndex - 1].id, true) : undefined}
      next={transcriptionGaps[inlineReviewIndex + 1] ? () => openInlineReview(transcriptionGaps[inlineReviewIndex + 1].id, true) : undefined}
      saved={closeInlineReview} />
  </SpeechReviewPopover>;

  return { transcriptionGaps, openInlineReview, closeInlineReview, reviewAnchor, popover, retryReview: snapshot?.incomplete ? reader?.retry : undefined };
}
