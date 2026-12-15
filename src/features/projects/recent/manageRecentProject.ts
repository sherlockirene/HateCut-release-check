import { projectType } from "../../../shared/product";
import {
  chooseDesktopProjectCopy, chooseDesktopProjectFolder, clearDesktopProjectCache, deleteDesktopProject,
  packageDesktopProject, renameDesktopProject, revealDesktopProject, saveDesktopProjectCopy,
} from "../../../platform/nativeProjects";
import { clearProjectCache, deleteProject, readProject } from "../../../platform/projects";
import { formatCacheBytes, projectName } from "../projectFiles";
import { readRecentProjects, recentKey, rememberRecentSource, sourcePrefix } from "./recentProjects";

export type ProjectAction = "clear" | "reveal-cache" | "reveal" | "save-as" | "rename" | "remove" | "delete" | "pack";

export async function manageRecentProject(desktop: boolean, loadProjects: () => Promise<void>,
  id: string, action: ProjectAction, value?: string) {
  if (id.startsWith(sourcePrefix)) {
    const path = id.slice(sourcePrefix.length);
    const name = readRecentProjects().find((project) => project.id === id)?.name ?? projectName(path);
    if (action === "clear") {
      const released = await clearDesktopProjectCache(path);
      await loadProjects();
      return released > 0 ? `已清理 ${formatCacheBytes(released)} 缓存` : "已清空缓存，全量缓存已关闭。";
    }
    if (action === "rename" || action === "remove" || action === "delete") {
      if (action === "delete") await deleteDesktopProject(path, value);
      if (action === "rename" && value) await renameDesktopProject(path, value);
      localStorage.setItem(recentKey, JSON.stringify(readRecentProjects().flatMap((project) =>
        project.id !== id ? [project] : action === "rename" && value ? [{ ...project, name: value }] : [])));
      await loadProjects();
      return;
    }
    if (action === "reveal" || action === "reveal-cache") {
      await revealDesktopProject(path, action === "reveal-cache");
    } else if (action === "pack") {
      const folder = await chooseDesktopProjectFolder();
      if (folder) {
        const output = `${folder}/${name.replace(/[\/:]/g, "-")}-素材包`;
        await packageDesktopProject(path, output);
        return "已打包项目和素材";
      }
    } else if (action === "save-as") {
      const output = await chooseDesktopProjectCopy(`${name.replace(/[\/:]/g, "-")}.podedit`, projectType);
      if (output) {
        const file = output.toLowerCase().endsWith(".podedit") ? output : `${output}.podedit`;
        await saveDesktopProjectCopy(path, file);
        rememberRecentSource(file, projectName(file));
        await loadProjects();
        return "已另存项目";
      }
    }
    return;
  }
  if (action === "delete") await deleteProject(id);
  else if (action === "clear") {
    const { project } = await readProject(id);
    if (desktop && project.sourceProject) await clearDesktopProjectCache(project.sourceProject.path);
    await clearProjectCache(id);
  }
  await loadProjects();
}
