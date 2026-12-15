import { Channel, invoke } from "@tauri-apps/api/core";
import { open, type DialogFilter } from "@tauri-apps/plugin-dialog";
import type { ImportItem } from "./nativeProjects";
import type { LiveIntent } from "../shared/liveIntent";
import type { MediaAsset, StructureKind, TrackDocument, WaveEdit } from "../shared/multitrack";

export type EditorAssetSnapshot = {
  change: number;
  assets: MediaAsset[];
  retainPlayback?: boolean;
  revision: number;
  intents: LiveIntent[];
};

export function readEditorAssets(path: string, known: number) {
  return invoke<EditorAssetSnapshot | null>("multitrack_assets", { path, known });
}

export type WaveformTarget = [assetId: string, streams: number[]];
type WaveformPeaks = [assetId: string, stream: number, peaks: number[]];

export function readEditorWaveforms(path: string, session: number, tracks: WaveformTarget[],
  onPeaks: (value: WaveformPeaks) => void) {
  const events = new Channel<WaveformPeaks>();
  events.onmessage = onPeaks;
  return invoke<void>("multitrack_waveform", { path, session, tracks, events });
}

type SourcePreview = { path: string; assetId: string; stream: number; startUs: number; endUs: number; review: boolean };

export function requestSourcePreview(request: SourcePreview) {
  return invoke<ArrayBuffer | number[]>("multitrack_preview", request);
}

export function chooseEditorImportFile(filters: DialogFilter[]) {
  return open({ filters });
}

export function ingestEditorMedia(path: string, items: ImportItem[], append: boolean) {
  return invoke<void>("project_ingest", { path, items, append });
}

export function importEditorProject(path: string, source: string) {
  return invoke<void>("multitrack_import", { path, source });
}

export function attachEditorSubtitle(path: string, assetId: string, stream: number, input: string) {
  return invoke<MediaAsset>("multitrack_import_srt", { path, assetId, stream, input });
}

export function addEditorMedia(path: string, input: string) {
  return invoke<MediaAsset>("multitrack_add", { path, input });
}

export function setEditorPrimaryTrack(path: string, assetId: string, stream: number, revision: number | undefined) {
  return invoke<MediaAsset>("multitrack_set_primary", { path, assetId, stream, revision });
}

type TrackEdition = { path: string; assetId: string; stream: number; revision: number };
type SourceTrackMark = Omit<TrackDocument["marks"][number], "anchor"> & { anchor: { scope: "source"; ids: string[] } };

export function readEditorTrackDocument(path: string, assetId: string, stream: number) {
  return invoke<TrackDocument>("multitrack_document", { path, assetId, stream });
}

export function addEditorTrackMark(request: TrackEdition & { mark: SourceTrackMark }) {
  return invoke<TrackDocument>("multitrack_add_mark", request);
}

export function writeEditorTrackStructure(request: TrackEdition & { entry: StructureKind & { wordId: string } }) {
  return invoke<TrackDocument>("multitrack_set_structure", request);
}

// Retain the old standalone-asset protocol. Current routes can still use the
// same native store through CLI; keeping this adapter does not enable UI edits.
type SourceWaveRange = { startUs: number; endUs: number };
export type SourceWaveAction =
  | ({ op: "move"; beforeUs: number } & SourceWaveRange)
  | ({ op: "delete" } & SourceWaveRange)
  | ({ op: "mute"; stream: number; keepStreams: number[] } & SourceWaveRange)
  | { op: "delete_words"; stream: number; ids: string[] }
  | { op: "undo" | "redo" };

export function editSourceWave(path: string, assetId: string, revision: number, action: SourceWaveAction) {
  return invoke<WaveEdit>("wave_edit", { path, assetId, revision, action });
}
