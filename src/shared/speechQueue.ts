export type SpeechCounts = {
  queued: number;
  running: number;
  done: number;
  failed: number;
  cancelled: number;
  review: number;
};

export type SpeechStage = "transcribe" | "align" | "annotate" | "punctuate";

export type SpeechAction = "enqueue" | "pause" | "resume" | "retry_failed" | "annotate" | "punctuate";

export type SpeechJob = SpeechCounts & {
  assetId: string;
  stream: number;
  kind?: "transcribe" | "align";
  transcribePending?: number;
  transcribedUs?: number;
  transcriptionTotalUs?: number;
  paused?: boolean;
  manualQueued?: number;
  manualRunning?: number;
  reviewed?: number;
  runningKind?: SpeechStage;
  issue?: { stage: SpeechStage; startUs: number; endUs: number };
  transcription?: SpeechCounts;
  alignment?: SpeechCounts;
  emotions?: SpeechCounts;
  punctuation?: SpeechCounts;
  error?: string | null;
};

export type SpeechRepairResult = { alignment: number; seams: number; queued?: number };

export type CueTarget = { assetId: string; stream: number; cueId: string };
export type CueIssue = CueTarget & {
  state: "review" | "failed" | "cancelled" | "confirmed";
  reason?: string | null;
  reasonCode?: string | null;
};

export type SpeechModels = {
  transcribe: string;
  align: string;
  vad: string | null;
  punctuate: string | null;
};

type AlignmentTarget = { assetId: string; stream: number; chunk: number };
export type TranscriptSaved = { phase: "transcriptSaved"; revision: number; change: number };
export type AlignmentEvent =
  | (AlignmentTarget & { phase: "alignStarted"; intervals: { startUs: number; endUs: number }[] })
  | (AlignmentTarget & { phase: "alignFinished"; success: boolean });
export type SpeechEvent = TranscriptSaved | AlignmentEvent;
