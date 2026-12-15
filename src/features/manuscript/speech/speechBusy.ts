export function projectBusy(error: unknown) {
  return !!error && typeof error === "object" && "code" in error && error.code === "PROJECT_BUSY";
}

// Only retry idempotent queue operations. A document edit must keep its version check.
export async function retrySpeechBusy<T>(run: () => Promise<T>, isCurrent: () => boolean): Promise<T> {
  return retrySpeechRequest(run, isCurrent, projectBusy);
}

export async function retrySpeechRequest<T>(run: () => Promise<T>, isCurrent: () => boolean,
  retryable: (error: unknown) => boolean): Promise<T> {
  for (let attempt = 0; ; attempt++) {
    try {
      return await run();
    } catch (error) {
      if (!retryable(error) || !isCurrent() || attempt >= 3) throw error;
      await new Promise((resolve) => setTimeout(resolve, 250 * 2 ** attempt));
      if (!isCurrent()) throw error;
    }
  }
}

export function speechFailure(error: unknown, fallback: string) {
  if (typeof error === "string") return error;
  if (!error || typeof error !== "object") return fallback;
  if ("code" in error && (error.code === "SPEECH_CONFIG" || error.code === "SPEECH_WORKER")) {
    return "本地语音组件暂不可用。你可以继续剪辑波形或导入已有字幕，检查语音配置后再试。";
  }
  return "message" in error && typeof error.message === "string" ? error.message : fallback;
}
