import type { ProjectEntry } from "../../../platform/projects";
import { isProjectFile, mediaExtensions, projectName } from "../projectFiles";

export const sourcePrefix = "source-project:";
export const recentKey = "podcast-source-projects";

export function readRecentProjects(): ProjectEntry[] {
  try {
    return (JSON.parse(localStorage.getItem(recentKey) ?? "[]") as ProjectEntry[])
      .filter((entry) => entry.id.startsWith(sourcePrefix))
      .map((entry) => ({
        ...entry, name: isProjectFile(entry.name) || mediaExtensions.includes(entry.name.split(".").pop()?.toLowerCase() ?? "")
          ? projectName(entry.name) : entry.name,
      }));
  }
  catch { return []; }
}

export function rememberRecentSource(path: string, name: string) {
  const entry = { id: sourcePrefix + path, name, updated: Date.now(), linked: true };
  localStorage.setItem(recentKey, JSON.stringify([entry, ...readRecentProjects().filter((project) => project.id !== entry.id)]));
}
