import type { Clip, Edit, Span } from "../features/timeline/timeline";

export type ManuscriptGroup = { id: number; start: number; label: string; level?: 1 | 2 | 3; summary?: string | null };

export type Emotion = "happy" | "sad" | "angry" | "fearful" | "disgusted" | "surprised";
export type SourceEmotion = {
  id: string;
  emotion: Emotion;
  startUs: number;
  endUs: number;
  stream: number;
  model: string;
  occurrence?: string;
};

export type ManuscriptClip = Clip & {
  text: string;
  group: number;
  untranscribed?: boolean;
  emotion?: SourceEmotion;
  characterTimed?: boolean;
  cut?: { position: number; label: string };
};

export type MainSequenceTrace = {
  frame: number;
  kind: "delete" | "move" | "move_origin" | "delete_partial" | "insert";
  text: string;
  moveId?: string;
  id?: string;
  reason?: string;
  deleteId?: string;
  fromFrame?: number;
  peerFrame?: number;
  canRestore?: boolean;
};

export type Workspace = {
  source: Span;
  groups: ManuscriptGroup[];
  order: string[];
  firstEdit: Edit;
  clipMap: { get(id: string): ManuscriptClip | undefined; values(): IterableIterator<ManuscriptClip> };
  paragraphs: { get(id: string): string | undefined };
  speech?: {
    pages: import("./speechPages").SpeechPage[];
    cues: ManuscriptClip[];
    untimed: import("./mainSequence").MainSequenceWord[];
    get(id: string): import("./mainSequence").MainSequenceWord | undefined;
  };
  editTraces?: { before: Map<string, MainSequenceTrace[]>; trailing: MainSequenceTrace[] };
};
