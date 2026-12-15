import { spawn, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, join } from "node:path";
import { pathToFileURL } from "node:url";
import { desktopPids, waitUntil } from "./dev-support.mjs";

const manifest = ["--manifest-path", "src-tauri/Cargo.toml", "--locked", "--offline"];
function read(file, args, missingAllowed = false) {
  const result = spawnSync(file, args, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  if (result.status === 0) return result.stdout;
  if (missingAllowed && result.status === 1) return result.stdout;
  throw new Error("无法确认开发实例或工具链状态，已停止。");
}

function existing() {
  const uid = String(process.getuid());
  const { build } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
  const port = new URL(build.devUrl).port;
  // Avoid both a normal single-instance activation and dev.mjs's closeDesktop.
  // A running web server or launcher may just be waiting for Rust to rebuild.
  return desktopPids(read("/bin/ps", ["-U", uid, "-o", "pid=,comm="])).length > 0 ||
    Boolean(read("/usr/sbin/lsof", ["-nP", "-t", "-iTCP:" + port, "-sTCP:LISTEN"], true).trim()) ||
    Boolean(read("/usr/bin/pgrep", ["-U", uid, "-f", "scripts/dev[.]mjs|tauri +dev([[:space:]]|$)"], true).trim());
}

export async function preview({ run, running, launch, wait = waitUntil, log = console.log }) {
  const ready = () => {
    const result = run("status");
    if (result.ok && result.result?.ready === true) return true;
    if (result.error?.code === "LIVE_OFFLINE") return false;
    throw new Error(result.error?.message || "开发窗口协议不匹配。");
  };
  if (!ready()) {
    let alive = () => true;
    if (running()) {
      log("检测到桌面应用或开发进程，等待当前目录的开发窗口连接…");
    } else {
      log("正在启动开发版，请保留本终端。不会关闭已有应用。");
      alive = launch();
    }
    await wait(() => {
      if (!alive()) throw new Error("开发版启动失败，请查看上方日志。");
      return ready();
    }, "未等到当前目录的开发窗口。请检查编译结果，或确认没有其他版本占用开发端口。", 300_000);
  }
  log("已连接开发版。正在使用临时项目演示，期间可手动操作中止。");
  const result = run("preview"); // Never retry the mutating request.
  const ack = result.result;
  if (!result.ok || !ack?.opened || !ack.speechStarted || ack.positionUs !== 32_000_000 || !ack.paused) {
    throw new Error(result.error?.message || "未收到完整演示回执，请检查开发窗口。");
  }
  log("已打开临时项目、启动转写、静默定位到 00:32，语音处理已暂停。返回首页即可结束。");
}

async function main() {
  if (process.platform !== "darwin" || process.argv.length !== 2) throw new Error("仅支持在 macOS 项目根目录运行 pnpm live:demo，不接受额外参数。");
  process.env.PATH += delimiter + join(process.env.CARGO_HOME || join(homedir(), ".cargo"), "bin");
  console.log("正在检查本地开发工具…");
  const build = spawnSync("cargo", ["build", ...manifest, "-j", "2", "--bin", "podcastctl", "--quiet"], { stdio: "inherit" });
  if (build.status !== 0) throw new Error("未能离线构建开发版 podcastctl。请先确认 pnpm dev 能正常运行。");
  const metadata = JSON.parse(read("cargo", ["metadata", ...manifest, "--no-deps", "--format-version", "1"]));
  const cli = join(metadata.target_directory, "debug", "podcastctl");
  await preview({
    running: existing,
    run: op => JSON.parse(read(cli, ["demo", op, "--live"], true) || "{}"),
    launch: () => {
      const child = spawn("pnpm", ["exec", "tauri", "dev"], { stdio: "inherit" });
      let failed = false;
      child.on("error", () => { failed = true; });
      return () => !failed && child.exitCode === null && child.signalCode === null;
    },
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(error => {
    console.error("演示未完成：", error.message);
    process.exitCode = 1;
  });
}
