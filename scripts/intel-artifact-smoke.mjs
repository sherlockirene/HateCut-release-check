import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";

const app = process.argv[2];
const configured = process.argv[3] === "--configured-updater";
const manual = process.argv[3] === "--manual-preview";
if (manual) assert.equal(process.env.HATECUT_MANUAL_PREVIEW_BUILD, "1");
if (configured || manual) assert.ok(["x64", "arm64"].includes(process.arch));
else assert.equal(process.arch, "x64");
assert.equal(process.env.GITHUB_ACTIONS, "true");
const home = realpathSync(mkdtempSync(join(tmpdir(), "hatecut-intel-home-")));
const suffix = ["Contents", "MacOS"];
const appBin = join(app, ...suffix, "podcast-desktop");
const cli = join(app, ...suffix, "podcastctl");
const fence = '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))(deny process-exec (regex #"/gh$"))';
const sandbox = "/usr/bin/sandbox-exec";
const env = { HOME: home, CFFIXED_USER_HOME: home, TMPDIR: home, PATH: "/usr/bin:/bin",
  HATECUT_INTEL_HOME_SMOKE: "1" };
const banner = "HATECUT_INTEL_ARTIFACT_HOME_READY";
try {
  const projectHome = join(home, "cli");
  mkdirSync(projectHome);
  const call = (exe, ...args) => JSON.parse(execFileSync(sandbox, ["-p", fence, exe, ...args], {
    env: { ...env, HOME: projectHome, CFFIXED_USER_HOME: projectHome }, cwd: projectHome, timeout: 20000, encoding: "utf8",
  }));
  const command = (...args) => {
    const reply = call(cli, ...args);
    assert.equal(reply.ok, true);
    return reply.result;
  };
  if (configured) {
    // With network denied this separate test channel must not report disabled.
    assert.equal(process.env.HATECUT_RELEASE_CHECK_BUILD, "1");
    const check = spawnSync(sandbox, ["-p", fence, cli, "update", "check"], {
      env, cwd: projectHome, timeout: 20000, encoding: "utf8",
    });
    assert.equal(JSON.parse(check.stdout).error?.code, "UPDATE_NETWORK");
  } else {
    const status = command("update", "check");
    assert.equal(status.channel, "disabled");
    assert.equal(status.available, false);
  }

  // Generate one second of 48 kHz mono PCM without Homebrew or a codec.
  // The actual packaged tools are the only media executables on this PATH.
  const rate = 48000, pcm = Buffer.alloc(rate * 2 + 44);
  pcm.write("RIFF", 0); pcm.writeUInt32LE(pcm.length - 8, 4);
  pcm.write("WAVEfmt ", 8); pcm.writeUInt32LE(16, 16); pcm.writeUInt16LE(1, 20);
  pcm.writeUInt16LE(1, 22); pcm.writeUInt32LE(rate, 24); pcm.writeUInt32LE(rate * 2, 28);
  pcm.writeUInt16LE(2, 32); pcm.writeUInt16LE(16, 34); pcm.write("data", 36); pcm.writeUInt32LE(rate * 2, 40);
  for (let frame = 0; frame < rate; frame++) {
    pcm.writeInt16LE(Math.round(4000 * Math.sin(2 * Math.PI * 440 * frame / rate)), 44 + frame * 2);
  }
  const input = join(projectHome, "tone.wav"), output = join(projectHome, "edited.wav");
  writeFileSync(input, pcm);
  const safeProjects = manual ? join(projectHome,
    "Library/Application Support/com.hatecut.manualpreview/Projects") : projectHome;
  mkdirSync(safeProjects, { recursive: true });
  if (manual) {
    const cliError = (...args) => JSON.parse(spawnSync(sandbox, ["-p", fence, cli, ...args], {
      env: { ...env, HOME: projectHome, CFFIXED_USER_HOME: projectHome }, cwd: projectHome,
      timeout: 20000, encoding: "utf8",
    }).stdout).error?.code;
    assert.equal(cliError("--project", join(projectHome, "separate.podedit"), "project", "create"), "PREVIEW_ISOLATED");
    assert.equal(cliError("--project", safeProjects + "/../../../../traversal.podedit", "project", "create"), "PREVIEW_ISOLATED");
    assert.equal(cliError("agent", "status"), "PREVIEW_AGENT_DISABLED");
  }
  const run = (...args) => command("--project", join(safeProjects, "fixture.podedit"), ...args);
  run("project", "create");
  run("asset", "add", "--input", input);
  const asset = ["--asset", "asset-1"];
  assert.equal(run("wave", "delete", ...asset, "--base-revision", "0", "--start-us", "0", "--end-us", "250000").sampleCount, 36000);
  run("wave", "export", ...asset, "--base-revision", "1", "--output", output);
  const probe = call(join(app, ...suffix, "PodcastMedia", "ffprobe"), "-v", "error",
    "-select_streams", "a:0", "-show_entries", "stream=time_base,duration_ts", "-of", "json", output);
  assert.equal(probe.streams[0].time_base, "1/48000");
  assert.equal(probe.streams[0].duration_ts, 36000);
  assert.deepEqual(readFileSync(input), pcm);
  console.log("macOS bundle: embedded CLI and media exported 750 ms from 1 s of synthetic input; source unchanged.");
  await new Promise((resolve, reject) => {
    // Start the real bundled executable, not a dev server or a second WebView.
    const child = spawn(sandbox, ["-p", fence, appBin], { env, cwd: home, stdio: ["ignore", "pipe", "pipe"] });
    let ready = false, buffer = "", diagnostic = "";
    const timer = setTimeout(() => child.kill("SIGKILL"), 75000);
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", text => { diagnostic = (diagnostic + text).slice(-1000); });
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", text => {
      buffer += text;
      const lines = buffer.split("\n");
      buffer = lines.pop().slice(-256);
      if (lines.some(line => line.trim() === banner) && !ready) {
        ready = true;
        child.kill("SIGTERM");
      }
    });
    child.once("close", (_code, signal) => {
      clearTimeout(timer);
      if (ready && signal === "SIGTERM") resolve();
      else reject(new Error("内置首页未回报可见 DOM 两帧: " + diagnostic.trim()));
    });
    child.once("error", error => { clearTimeout(timer); reject(error); });
  });
  console.log("macOS bundle: bundled WKWebView reached visible Home DOM and two frames.");
} finally {
  rmSync(home, { recursive: true, force: true });
}
