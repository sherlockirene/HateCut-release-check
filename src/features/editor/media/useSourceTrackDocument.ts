import { useEffect, useState } from "react";
import { readEditorTrackDocument } from "../../../platform/nativeEditorMedia";
import type { TrackDocument } from "../../../shared/multitrack";
import { projectError } from "../../projects/projectError";

export function useSourceTrackDocument(path: string, assetId: string | undefined, stream: number | undefined,
  aligned: boolean, change: number, setError: (error: string) => void) {
  const [loaded, setLoaded] = useState<{ id: string; stream: number; value: TrackDocument }>();
  const document = aligned && loaded?.id === assetId && loaded?.stream === stream ? loaded?.value : undefined;

  useEffect(() => {
    let active = true;
    if (assetId && stream !== undefined && aligned) {
      void readEditorTrackDocument(path, assetId, stream).then((value) => {
        if (active) setLoaded({ id: assetId, stream, value });
      }).catch((failure: unknown) => { if (active) setError(projectError(failure)); });
    }
    return () => { active = false; };
  }, [path, assetId, stream, aligned, change, setError]);

  function acceptTrackWrite(id: string, writtenStream: number, value: TrackDocument) {
    setLoaded(current => current?.id === id && current.stream === writtenStream ? { id, stream: writtenStream, value } : current);
  }

  return { document, acceptTrackWrite };
}
