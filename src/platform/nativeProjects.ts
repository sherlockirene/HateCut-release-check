import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

export type ImportItem = { input: string; subtitle?: string; stream?: number };

export const introDemoAvailable = () => invoke<boolean>("intro_demo_available");
export const createIntroDemo = () => invoke<string>("intro_demo_create");

export async function createDesktopProject(title: string, items: ImportItem[], append: boolean, retainPlayback = false, cacheBudgetMib?: number) {
  const folder = import.meta.env.VITE_HATECUT_MANUAL_PREVIEW === "1"
    ? "manual-preview" // The native preview chooses its isolated Projects directory.
    : await open({ directory: true, multiple: false, title: "选择项目保存位置" });
  if (!folder) return;
  return invoke<string>("project_create_in", {
    folder, title, items, append, ...(retainPlayback ? { retainPlayback: true } : {}),
    ...(cacheBudgetMib === undefined ? {} : { cacheBudgetMib }),
  });
}

export type DeletePreview = { directory: boolean; target: string; token: string };

export function previewDesktopDelete(path: string) {
  return invoke<DeletePreview>("project_delete_preview", { path });
}

export async function deleteDesktopProject(path: string, token?: string) {
  if (!token) throw new Error("请先确认要移到废纸篓的项目。");
  await invoke("project_delete", { path, token });
}

type RecentProjectInfo = {
  cacheBytes: number;
  cacheAvailable: boolean;
  retainPlayback: boolean;
  storageId?: string | null;
  title: string | null;
};

export function readRecentProjectInfo(path: string) {
  return invoke<RecentProjectInfo>("project_files", { path });
}

type OpenProjectInfo = { missingMedia: string[]; title?: string | null };

export async function prepareDesktopProjectOpen(path: string) {
  await invoke<void>("multitrack_open", { path, create: false });
  return invoke<OpenProjectInfo>("project_files", { path });
}

export function setActiveDesktopProject(path: string | null) {
  return invoke<void>("active_project", { path });
}

export function takePendingDesktopProjectOpen() {
  return invoke<string | null>("project_take_open");
}

export function listenForDesktopProjectOpen(onOpen: () => void) {
  return listen("open-project-file", onOpen);
}

export function chooseDesktopProjectFile(name: string, extensions: string[]) {
  return open({ filters: [{ name, extensions }] });
}

export function chooseDesktopProjectFolder() {
  return open({ directory: true });
}

export function chooseDesktopProjectCopy(defaultPath: string, projectType: string) {
  return save({ defaultPath, filters: [{ name: projectType, extensions: ["podedit"] }] });
}

export function relinkDesktopProject(path: string, folder: string) {
  return invoke<number>("project_relink", { path, folder });
}

export function clearDesktopProjectCache(path: string) {
  return invoke<number>("wave_clear_cache", { path });
}

export function renameDesktopProject(path: string, name: string) {
  return invoke<void>("project_rename", { path, name });
}

export function revealDesktopProject(path: string, cache: boolean) {
  return invoke<void>("project_reveal", { path, cache });
}

export function packageDesktopProject(path: string, output: string) {
  return invoke<void>("project_package", { path, output });
}

export function saveDesktopProjectCopy(path: string, output: string) {
  return invoke<void>("project_save_as", { path, output });
}
