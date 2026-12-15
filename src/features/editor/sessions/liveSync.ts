import { useEffect, useRef, useState } from "react";
import { readLiveProjectSince, writeLiveProject } from "../../../platform/nativeLiveProjects";
import type { LiveSession, LiveSnapshot, LiveWrite, ProjectData } from "../../../shared/liveProject";
import type { Workspace } from "../../../shared/workspace";

export type { Draft, LiveSession, LiveSnapshot, Placement, ProjectData } from "../../../shared/liveProject";

export function mergeSnapshot(current: LiveSnapshot, next: LiveSnapshot): LiveSnapshot {
  if (next.change <= current.change) return current;
  return {
    ...next,
    draft: next.revision === current.revision ? current.draft : next.draft,
    data: next.data.marks.length === current.data.marks.length ? current.data : next.data,
  };
}

export function liveWorkspace(data: ProjectData): Workspace {
  const boundaries = new Set(data.paragraphStarts);
  const paragraphs = new Map<string, string>();
  let current = "";
  let group = -1;
  for (const clip of data.clips) {
    if (group !== clip.group || boundaries.has(clip.id)) current = clip.id;
    paragraphs.set(clip.id, current);
    group = clip.group;
  }
  return {
    source: data.source,
    groups: data.groups,
    order: data.clips.map(({ id }) => id),
    firstEdit: data.initialDraft,
    clipMap: new Map(data.clips.map((clip) => [clip.id, clip])),
    paragraphs,
  };
}

function errorText(error: unknown) {
  if (typeof error === "object" && error && "message" in error) return String(error.message);
  return typeof error === "string" ? error : "无法访问协作项目。";
}

export function useLiveProject(session: LiveSession | undefined, active: boolean) {
  const [snapshot, setSnapshot] = useState(session?.snapshot);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const latest = useRef(session?.snapshot);
  const writing = useRef(false);
  const pending = useRef(false);
  const path = session?.path;

  function accept(next: LiveSnapshot | null) {
    if (!next || !latest.current) return;
    const merged = mergeSnapshot(latest.current, next);
    if (merged !== latest.current) {
      latest.current = merged;
      setSnapshot(merged);
    }
  }

  useEffect(() => {
    if (!path || !active) return;
    const currentPath = path;
    let stopped = false;
    async function sync() {
      if (pending.current || writing.current || !latest.current) return;
      pending.current = true;
      try {
        const next = await readLiveProjectSince(currentPath, latest.current.change);
        if (!stopped) accept(next);
      } catch (failure) {
        if (!stopped) setError(errorText(failure));
      } finally {
        pending.current = false;
      }
    }
    void sync();
    const timer = window.setInterval(() => void sync(), 400);
    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
  }, [path, active]);

  async function write(request: LiveWrite) {
    if (!path || writing.current) return false;
    writing.current = true;
    setBusy(true);
    setError("");
    try {
      const next = await writeLiveProject(path, request);
      accept(next);
      return true;
    } catch (failure) {
      setError(errorText(failure));
      return false;
    } finally {
      writing.current = false;
      setBusy(false);
    }
  }

  return { snapshot, busy, error, write };
}
