import type { SpeechStage } from "./speechQueue";

export type SpeechIssueState = "review" | "failed";
export type SpeechIssueTarget = { startUs: number; endUs: number; cueId?: string; text?: string; current?: string | null; reason?: string };
export type SpeechIssue = SpeechIssueTarget & { id: number; targets: SpeechIssueTarget[] };
export type SpeechIssuePage = { items: SpeechIssue[]; total: number; nextOffset?: number | null };
export type SpeechIssueFilter = { assetId: string; stream: number; stage: SpeechStage; state: SpeechIssueState };
export type SpeechReviewDetail = { revision: number; current?: string | null; candidate?: string | null;
  startUs: number; endUs: number; canChange: boolean };
export type SpeechReviewDecision = "keep" | "accept" | "correct";
export type ReviewKey = { chunkId: number; cueId?: string };
export type ReviewRequest = ReviewKey & { decision: SpeechReviewDecision; revision: number; text?: string };
