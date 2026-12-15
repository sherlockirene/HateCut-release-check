import { PhysicalSize, currentMonitor, getCurrentWindow } from "@tauri-apps/api/window";

async function resizeWorkspaceWindow(mode: "editor" | "home", isCurrent: () => boolean) {
  const window = getCurrentWindow();
  const [monitor, size, fullscreen, maximized] = await Promise.all([
    currentMonitor(), window.innerSize(), window.isFullscreen(), window.isMaximized(),
  ]);
  if (!monitor || fullscreen || maximized || !isCurrent()) return;

  const { workArea, scaleFactor } = monitor;
  const editor = mode === "editor";
  const targetWidth = Math.floor(Math.min((editor ? 1440 : 960) * scaleFactor, workArea.size.width * 0.92));
  const targetHeight = Math.floor(Math.min((editor ? 900 : 660) * scaleFactor, workArea.size.height * 0.92));
  const width = editor ? Math.max(size.width, targetWidth) : Math.min(size.width, targetWidth);
  const height = editor ? Math.max(size.height, targetHeight) : Math.min(size.height, targetHeight);
  if (width === size.width && height === size.height) return;

  await window.setSize(new PhysicalSize(width, height));
  if (isCurrent()) await window.center();
}

export const expandEditorWindow = (isCurrent: () => boolean) => resizeWorkspaceWindow("editor", isCurrent);
export const restoreHomeWindow = (isCurrent: () => boolean) => resizeWorkspaceWindow("home", isCurrent);
