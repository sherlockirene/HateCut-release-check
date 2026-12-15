import type { LiveIntent } from "./liveIntent";
import type { ManuscriptClip, Workspace } from "./workspace";
import type { Mark } from "../features/manuscript/annotations/marks";
import type { Edit, Span } from "../features/timeline/timeline";

export type Placement = { chapter: number; paragraph: string };
export type Draft = Edit & { moved: string[]; placements: Record<string, Placement> };

export type ProjectData = {
  source: Span;
  clips: ManuscriptClip[];
  groups: Workspace["groups"];
  paragraphStarts: string[];
  initialDraft: Draft;
  marks: Mark[];
};

export type LiveSnapshot = {
  data: ProjectData;
  revision: number;
  change: number;
  draft: Draft;
  intents: LiveIntent[];
  canUndo: boolean;
  canRedo: boolean;
};

export type LiveSession = { path: string; snapshot: LiveSnapshot };

export type LiveWrite =
  | { op: "commit"; revision: number; draft: Draft }
  | { op: "approve"; id: number }
  | { op: "add_mark"; mark: Mark }
  | { op: "undo" | "redo"; revision: number };
