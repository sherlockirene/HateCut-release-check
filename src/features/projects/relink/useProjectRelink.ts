import { useState } from "react";
import { chooseDesktopProjectFolder, relinkDesktopProject } from "../../../platform/nativeProjects";
import { projectError } from "../projectError";

export type MissingProjectMedia = { path: string; files: string[]; name: string };

export function useProjectRelink(openSource: (path: string, name: string) => Promise<void>,
  reopen: (path: string, name: string) => Promise<void>) {
  const [missing, setMissing] = useState<MissingProjectMedia>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  function show(project: MissingProjectMedia) {
    setError("");
    setMissing(project);
  }

  async function openWithoutMedia() {
    if (!missing) return;
    setBusy(true);
    try { await openSource(missing.path, missing.name); }
    catch (failure) { setError(projectError(failure)); }
    finally { setBusy(false); }
  }

  async function chooseFolder() {
    if (!missing) return;
    setBusy(true); setError("");
    try {
      const folder = await chooseDesktopProjectFolder();
      if (!folder) return;
      const count = await relinkDesktopProject(missing.path, folder);
      await reopen(missing.path, missing.name);
      if (!count) setError("在所选目录中找不到同名且时长与音轨匹配的素材。");
    } catch (failure) { setError(projectError(failure)); }
    finally { setBusy(false); }
  }

  return { missing, busy, error, show, close: () => setMissing(undefined), openWithoutMedia, chooseFolder };
}
