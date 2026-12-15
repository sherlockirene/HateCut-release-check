import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { readRecentProjectInfo } from "../../../platform/nativeProjects";
import { listProjects, type ProjectEntry } from "../../../platform/projects";
import { recentLoaded, sizesLoaded } from "../../../platform/startup";
import { projectError } from "../projectError";
import { readRecentProjects, sourcePrefix } from "./recentProjects";

export function useRecentProjects(desktop: boolean) {
  const [projects, setProjects] = useState<ProjectEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [listError, setListError] = useState("");
  const activeRequest = useRef<symbol | null>(null);

  // Keep request ownership tied to this mounted list owner and desktop mode.
  useLayoutEffect(() => {
    activeRequest.current = Symbol();
    return () => { activeRequest.current = null; };
  }, [desktop]);

  const loadProjects = useCallback(async () => {
    if (activeRequest.current === null) return;
    const request = Symbol();
    activeRequest.current = request;
    const [stored] = await Promise.allSettled([listProjects()]);
    if (activeRequest.current !== request) return;
    const items = [...(stored.status === "fulfilled" ? stored.value : []), ...(desktop ? readRecentProjects() : [])]
      .filter((entry) => entry.id !== "live-sample").sort((a, b) => b.updated - a.updated);
    recentLoaded();
    setProjects(items);
    setListError(stored.status === "rejected" ? `读取项目失败。 ${projectError(stored.reason)}` : "");
    const usage = await Promise.all(items.filter((entry) => entry.linked).map(async ({ id }) => {
      try {
        const info = await readRecentProjectInfo(id.slice(sourcePrefix.length));
        return [id, info] as const;
      } catch { return [id, undefined] as const; }
    }));
    if (activeRequest.current !== request) return;
    const sizes = new Map(usage);
    setProjects(items.map((item) => {
      const info = sizes.get(item.id);
      return { ...item, cacheBytes: info?.cacheBytes, cacheAvailable: info?.cacheAvailable, retainPlayback: info?.retainPlayback, storageId: info?.storageId, name: info?.title || item.name };
    }));
    sizesLoaded();
    setLoading(false);
  }, [desktop]);

  return { projects, loading, listError, setListError, loadProjects };
}
