import { useRef, useState } from "react";
import { readMainDocument, readManuscriptChanges } from "../../../platform/nativeManuscript";
import type { MainSequenceDocument } from "../../../shared/mainSequence";
import { applyManuscriptChanges } from "./manuscriptChanges";

type Timeline = MainSequenceDocument["timeline"];
type Options = {
  onAudioChange(previous: Timeline, next: Timeline): void;
  beginTiming(): number | undefined;
  onPublished(started: number, revision: number): void;
};

// The editor owns triggers, playback and paint tracing. This hook only
// coordinates reads; it never polls or schedules background work itself.
export function useMainDocument(path: string, options: Options) {
  const [mainDocument, setMainDocument] = useState<MainSequenceDocument>();
  const mainRefresh = useRef<{ path: string; request: Promise<void> }>(undefined);
  const latestMainDocument = useRef<MainSequenceDocument>(undefined);
  const projectPath = useRef(path);
  if (projectPath.current !== path) { latestMainDocument.current = undefined; projectPath.current = path; }

  function isCurrentProject() {
    return projectPath.current === path;
  }

  function publishMainDocument(document: MainSequenceDocument) {
    if (!isCurrentProject()) return false;
    const current = latestMainDocument.current;
    if (current === document || (current?.revision ?? -1) > document.revision ||
        (current?.change ?? -1) > (document.change ?? -1)) return false;
    latestMainDocument.current = document;
    if (current && current.audioRevision !== document.audioRevision) {
      options.onAudioChange(current.timeline, document.timeline);
    }
    setMainDocument(document);
    return true;
  }

  async function refreshMainDocument(minRevision?: number, minChange?: number) {
    const meetsTarget = () => {
      const current = latestMainDocument.current;
      return current && (minChange !== undefined || minRevision !== undefined) &&
        (minChange === undefined || (current.change ?? -1) >= minChange) &&
        (minRevision === undefined || current.revision >= minRevision);
    };
    if (meetsTarget()) return;
    if (mainRefresh.current?.path === path) {
      await mainRefresh.current.request;
      if (meetsTarget() || minRevision === undefined && minChange === undefined) return;
    }
    if (!isCurrentProject()) return;
    const started = options.beginTiming();
    async function read() {
      const base = latestMainDocument.current;
      let document: MainSequenceDocument | undefined;
      if (base?.change !== undefined) {
        const feed = await readManuscriptChanges(path, base.change);
        if (!feed.reset) document = applyManuscriptChanges(base, feed.changes);
      }
      document ??= await readMainDocument(path);
      if ((minRevision !== undefined && document.revision < minRevision) ||
          (minChange !== undefined && (document.change ?? minChange) < minChange)) {
        throw new Error("剪辑稿同步尚未完成。");
      }
      if (publishMainDocument(document) && started !== undefined) options.onPublished(started, document.revision);
    }
    const request = read().finally(() => {
      if (mainRefresh.current?.request === request) mainRefresh.current = undefined;
    });
    mainRefresh.current = { path, request };
    await request;
  }

  return { mainDocument, latestMainDocument, isCurrentProject, refreshMainDocument };
}
