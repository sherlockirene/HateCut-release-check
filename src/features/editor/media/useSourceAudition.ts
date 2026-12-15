import { requestSourcePreview } from "../../../platform/nativeEditorMedia";
import { useEffect, useRef, useState } from "react";
import type { MediaAsset } from "../../../shared/multitrack";
import type { SpeechIssueTarget } from "../../manuscript/speech/SpeechIssues";
import { projectError } from "../../projects/projectError";

// A short source preview is separate from the main sequence player. Only
// this preview owns its request token and the temporary audio URL.
export function useSourceAudition(path: string, stop: (keepPosition: boolean) => void) {
  const [audition, setAudition] = useState<{ assetId: string; stream: number; url?: string; error?: string; issue?: boolean }>();
  const auditionRequest = useRef(0);
  const auditionUrl = useRef<string | undefined>(undefined);

  useEffect(() => () => {
    auditionRequest.current++;
    if (auditionUrl.current) URL.revokeObjectURL(auditionUrl.current);
    auditionUrl.current = undefined;
  }, [path]);

  function clearSourceAudition() {
    auditionRequest.current++;
    if (auditionUrl.current) URL.revokeObjectURL(auditionUrl.current);
    auditionUrl.current = undefined;
    setAudition(undefined);
  }

  async function previewSource(item: MediaAsset, stream: number, issue?: SpeechIssueTarget) {
    const startUs = issue?.startUs ?? 0;
    const endUs = Math.min(item.media.durationUs ?? 0, issue?.endUs ?? 12_000_000, startUs + 20_000_000);
    if (endUs <= startUs) {
      if (issue) setAudition({ assetId: item.id, stream, issue: true, error: "这个时间范围没有可试听的源音频。" });
      return;
    }
    stop(true);
    clearSourceAudition();
    const request = auditionRequest.current;
    const selection = { assetId: item.id, stream, issue: Boolean(issue) };
    setAudition(selection);
    try {
      const bytes = await requestSourcePreview({ path, assetId: item.id, stream, startUs, endUs, review: Boolean(issue) });
      if (request !== auditionRequest.current) return;
      const data = Array.isArray(bytes) ? Uint8Array.from(bytes).buffer : bytes;
      const url = URL.createObjectURL(new Blob([data], { type: "audio/wav" }));
      auditionUrl.current = url;
      setAudition({ ...selection, url });
    } catch (failure) {
      if (request === auditionRequest.current) setAudition({ ...selection, error: projectError(failure) });
    }
  }

  return { audition, previewSource, clearSourceAudition };
}
