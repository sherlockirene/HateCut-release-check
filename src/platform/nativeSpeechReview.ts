import { invoke } from "@tauri-apps/api/core";
import type { ReviewKey, ReviewRequest, SpeechIssueFilter, SpeechIssuePage, SpeechReviewDetail } from "../shared/speechReview";

export function readSpeechIssuePage(path: string, filter: SpeechIssueFilter, offset: number) {
  return invoke<SpeechIssuePage>("speech_action", { path, action: { op: "issues", ...filter, offset, limit: 20 } });
}

export function readSpeechReviewDetail(path: string, key: ReviewKey) {
  return invoke<SpeechReviewDetail>("speech_action", { path, action: { op: "review_detail", ...key } });
}

export function resolveSpeechReview(path: string, request: ReviewRequest) {
  return invoke<void>("speech_action", { path, action: { op: "resolve_review", request } });
}
