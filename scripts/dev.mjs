import { execFileSync, execSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, delimiter } from "node:path";
import { createServer } from "node:net";
import { fileURLToPath } from "node:url";
import { desktopPids, waitUntil } from "./dev-support.mjs";

const { build } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
const url = new URL(build.devUrl);
const run = (file, args) => execFileSync(file, args, { encoding: "utf8", windowsHide: true }).trim();

function portAvailable() {
  return new Promise(resolve => {
    const server = createServer();
    server.once("error", () => resolve(false));
    server.listen(Number(url.port), url.hostname, () => server.close(() => resolve(true)));
  });
}

async function closeDesktop() {
  if (process.platform === "win32") {
    run("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", `
      $ErrorActionPreference = 'Stop'
      $session = (Get-Process -Id $PID).SessionId
      Get-Process |
        Where-Object { $_.ProcessName -eq "podcast-desktop" -and $_.SessionId -eq $session } | ForEach-Object {
          if (!$_.CloseMainWindow() -or !$_.WaitForExit(12000)) { throw 'Please close the editor first.' }
        }`]);
    return;
  }
  const find = () => desktopPids(run("ps", ["-U", String(process.getuid()), "-o", "pid=,comm="]));
  const pids = find();
  if (!pids.length) return;
  console.log("正在关闭旧版应用…");
  for (const pid of pids) {
    if (process.platform === "darwin") {
      run("osascript", ["-l", "JavaScript", "-e", `ObjC.import('AppKit');
        const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(${pid});
        if (app && !app.terminate) throw Error('The editor refused to quit');`]);
    } else {
      process.kill(pid, "SIGTERM");
    }
  }
  await waitUntil(() => !find().length, "旧窗口尚未退出，请检查是否有待保存的更改。");
}

async function main() {
  process.env.PATH += delimiter + join(process.env.CARGO_HOME || join(homedir(), ".cargo"), "bin");
  try {
    run("cargo", ["--version"]);
  } catch {
    throw new Error("找不到可用的 Cargo，请先安装 Rust 工具链并检查 PATH。");
  }
  const installed = "node_modules/.pnpm/lock.yaml";
  if (!existsSync("node_modules/@tauri-apps/cli") || !existsSync("node_modules/vite") ||
      !existsSync(installed) || !readFileSync(installed).equals(readFileSync("pnpm-lock.yaml"))) {
    execSync("pnpm install --frozen-lockfile", { stdio: "inherit" });
  }
  const { default: tauri } = await import("@tauri-apps/cli/main.js");
  await closeDesktop();
  await waitUntil(portAvailable, `开发端口 ${url.port} 仍被占用，请确认之前的开发进程已结束。`);
  // Let Tauri compute Cargo's target, profile and features for both binaries.
  // An explicit runner in a caller's config or flags can still override this default.
  const runner = fileURLToPath(new URL("./dev-cargo.sh", import.meta.url));
  await tauri.run(["dev", "--config", JSON.stringify({ build: { runner } }), ...process.argv.slice(2)], "pnpm dev");
}

main().catch(error => {
  console.error("桌面开发启动失败", error.message);
  process.exitCode = 1;
});
