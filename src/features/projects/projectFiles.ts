export const projectExtensions = ["podedit", "sqlite", "sqlite3", "db"];
export const mediaExtensions = ["mkv", "mka", "wav", "mp3", "m4a", "flac", "mp4", "mov", "ogg", "aac", "webm", "aiff", "aif"];
export const subtitleExtensions = ["srt", "txt"];

export function fileLabel(path: string) {
  return path.split(/[\\/]/).pop() ?? path;
}

export function projectName(path: string) {
  return fileLabel(path).replace(/\.[^.]+$/, "");
}

export function isProjectFile(path: string) {
  return projectExtensions.includes(path.split(".").pop()?.toLowerCase() ?? "");
}

export function matchSidecar(media: string, subtitles: string[]) {
  const stem = projectName(media).normalize().toLowerCase();
  const matches = subtitles.filter((subtitle) => projectName(subtitle).normalize().toLowerCase() === stem);
  return matches.length === 1 ? matches[0] : undefined;
}

export function formatCacheBytes(bytes?: number) {
  if (bytes === undefined) return "—";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let size = bytes / 1024;
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) { size /= 1024; unit++; }
  return `${Number(size.toFixed(1))} ${units[unit]}`;
}
