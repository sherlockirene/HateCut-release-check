import { useEffect, useState, type Dispatch, type SetStateAction } from "react";
import { readEditorAssets, type EditorAssetSnapshot } from "../../../platform/nativeEditorMedia";
import type { MediaAsset } from "../../../shared/multitrack";
import { projectError } from "../../projects/projectError";

export function useProjectAssetInventory(path: string, setAssets: Dispatch<SetStateAction<MediaAsset[]>>,
  setRetainPlayback: (retain: boolean) => void) {
  const [change, setChange] = useState(-1);
  const [review, setReview] = useState<Pick<EditorAssetSnapshot, "revision" | "intents">>();
  const [assetReadError, setAssetReadError] = useState("");

  useEffect(() => {
    let active = true;
    let known = -1;
    let pending = false;
    async function refresh() {
      if (pending) return;
      pending = true;
      try {
        const result = await readEditorAssets(path, known);
        if (active && result) {
          known = result.change;
          if (typeof result.retainPlayback === "boolean") setRetainPlayback(result.retainPlayback);
          setChange(result.change);
          setReview({ revision: result.revision, intents: result.intents });
          setAssets((current) => JSON.stringify(current) === JSON.stringify(result.assets) ? current : result.assets);
        }
        if (active) setAssetReadError("");
      } catch (failure) {
        if (active) setAssetReadError(projectError(failure));
      } finally {
        pending = false;
      }
    }
    void refresh();
    const timer = window.setInterval(() => void refresh(), 700);
    return () => { active = false; window.clearInterval(timer); };
  }, [path, setAssets, setRetainPlayback]);

  return { change, review, assetReadError };
}
