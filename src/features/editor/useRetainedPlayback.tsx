import { createRetainedPlaybackRequest, type RetainedPlaybackProgress as Progress } from "../../platform/nativePlayback";
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import type { MediaAsset } from "../../shared/multitrack";
import { projectError } from "../projects/projectError";

type State = { value?: Progress; error?: string };

export function retentionLabel({ totalBytes, readyBytes, complete }: Progress) {
  if (totalBytes > 0 && complete && readyBytes === totalBytes) return "上次核验已就绪 100%";
  if (!totalBytes) return "等待素材";
  const percent = Math.max(0, Math.min(99, Math.floor(100 * readyBytes / totalBytes)));
  return readyBytes === totalBytes ? "核对中" : `已缓存 ${percent}%`;
}

// Drive one subscription at project level. Changing tracks can remount the
// task panel but must never start another project-wide decoder. Only this
// small row re-renders on progress, not the entire transcript.
function progressStore() {
  let state: State = {};
  const notify = new Set<() => void>();
  return {
    subscribe(fn: () => void) { notify.add(fn); return () => { notify.delete(fn); }; },
    snapshot() { return state; },
    update(next: State) { state = next; for (const fn of notify) fn(); },
  };
}

function CacheRow({ store, retry }: { store: ReturnType<typeof progressStore>; retry(): void }) {
  const { value, error } = useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
  if (!value && !error) return null;
  return <div className="speech-panel-actions">
    <p><strong>全量播放缓存</strong> · {error ? "未完成" : retentionLabel(value!)}{error && ` · ${error}`}</p>
    {error && <button type="button" onClick={retry}>重试补全</button>}
  </div>;
}

export function useRetainedPlayback(path: string, session: number | undefined, enabled: boolean, assets: MediaAsset[]) {
  const [attempt, retry] = useState(0);
  const sources = !enabled || !assets.length ? undefined : JSON.stringify(assets.map(({ id, path, media }) =>
    [id, path, media.durationUs, media.tracks.map(t => t.streamIndex)]));
  const store = useMemo(progressStore, [path, session, sources, attempt]);
  useEffect(() => {
    if (!session || !sources) return;
    let active = true;
    void Promise.resolve().then(async () => {
      if (!active) return;
      const run = createRetainedPlaybackRequest(path, session, value => { if (active) store.update({ value }); });
      try {
        const result = await run();
        if (active) store.update(result ? { value: result } : {});
      } catch (e) {
        if (active) store.update({ error: projectError(e) });
      } finally {
        active = false;
      }
    });
    return () => { active = false; };
  }, [path, session, sources, store]);
  return enabled && sources && session ? <CacheRow store={store} retry={() => retry(n => n + 1)} /> : null;
}
