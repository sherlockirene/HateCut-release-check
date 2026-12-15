export type LiveOperation = { op: "delete"; ids: string[] } | { op: "move"; ids: string[]; before: string | null }
  | { op: "wave_delete"; assetId: string; startUs: number; endUs: number }
  | { op: "wave_mute"; assetId: string; startUs: number; endUs: number; stream: number; keepStreams: number[] };

export type LiveIntent = {
  id: number;
  baseRevision: number;
  title: string;
  status: "pending" | "approved" | "applied";
  operations: LiveOperation[];
};
