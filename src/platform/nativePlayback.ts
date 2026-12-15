import { Channel, invoke } from "@tauri-apps/api/core";
import type { CacheFrameRange, WaveEdit } from "../shared/multitrack";

export type NativePlaybackActivity = { assetId: string; stream: number; source: CacheFrameRange };

type PlaybackStatus = {
  phase: "preparing" | "playing" | "finished" | "stopped" | "failed";
  positionUs: number;
  firstBufferUs?: number | null;
  underruns?: number;
  revision?: number;
  error?: unknown;
  caching: NativePlaybackActivity[];
};

type StartPlayback = {
  path: string;
  assetId: string | null;
  id: number;
  request: { revision: number; audioRevision: number; startUs: number; original: boolean; stream: number | null };
};

export function startNativePlayback({ path, assetId, id, request }: StartPlayback,
  onChange: (activity: NativePlaybackActivity[]) => void) {
  const cacheEvents = new Channel<NativePlaybackActivity[]>();
  cacheEvents.onmessage = onChange;
  return invoke<void>("wave_play_start", { path, assetId, id, cacheEvents, request });
}

export function nativePlaybackStatus(id: number) {
  return invoke<PlaybackStatus | null>("wave_play_status", { id });
}

export function stopNativePlayback(id: number) {
  return invoke<PlaybackStatus | null>("wave_play_stop", { id });
}

export function readPlaybackWave(path: string, assetId: string) {
  return invoke<WaveEdit>("wave_info", { path, assetId });
}

type CacheRead = {
  path: string;
  assetId?: string | null;
  audioRevision: number;
  stream?: number | null;
  original: boolean;
};

export function readNativePlaybackCache(request: CacheRead) {
  return invoke<{ ready: CacheFrameRange[] }>("wave_cache_read", request);
}

export type RetainedPlaybackProgress = { totalBytes: number; readyBytes: number; complete: boolean };

export function createRetainedPlaybackRequest(path: string, session: number, onProgress: (value: RetainedPlaybackProgress) => void) {
  const events = new Channel<RetainedPlaybackProgress>();
  events.onmessage = onProgress;
  return () => invoke<RetainedPlaybackProgress | null>("project_retain_playback", { path, session, events });
}
