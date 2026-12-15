import { Channel, invoke } from "@tauri-apps/api/core";
import type { SpeechEvent, SpeechModels } from "../shared/speechQueue";

export function readSpeechModels(path: string) {
  return invoke<SpeechModels>("speech_action", { path, action: { op: "models" } });
}

export function prepareSpeechWorker(path: string) {
  return invoke<void>("speech_action", { path, action: { op: "prepare" } });
}

export function setSpeechEditorLease(path: string, active: boolean) {
  return invoke<void>("speech_action", { path, action: { op: "editor", active } });
}

export function signalSpeechPlaybackBudget(path: string) {
  return invoke<void>("speech_action", { path, action: { op: "budget", busy: true } });
}

export function focusSpeechWork(path: string, target: { assetId: string; stream: number }, atUs: number) {
  return invoke<void>("speech_action", { path, action: { op: "focus", ...target, atUs } });
}

// A retry belongs to the same session and must reuse its event channel.
export function createSpeechWorkerRequest(path: string, session: number, onEvent: (event: SpeechEvent) => void) {
  const speechEvents = new Channel<SpeechEvent>();
  speechEvents.onmessage = onEvent;
  return () => invoke<void>("speech_run", { path, session, speechEvents });
}
