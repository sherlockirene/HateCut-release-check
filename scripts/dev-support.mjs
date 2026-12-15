import { setTimeout as sleep } from "node:timers/promises";

export function desktopPids(output) {
  return output.split(/\r?\n/).flatMap(line => {
    const match = /^\s*(\d+)\s+(?:.*\/)?podcast-desktop\s*$/.exec(line);
    return match ? [Number(match[1])] : [];
  });
}

export async function waitUntil(ready, message, timeout = 12000) {
  const deadline = Date.now() + timeout;
  while (!await ready()) {
    if (Date.now() >= deadline) throw new Error(message);
    await sleep(150);
  }
}
