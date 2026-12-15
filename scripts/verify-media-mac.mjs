import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";

export function verifyMedia(cli, matrix = false) {
  const cwd = mkdtempSync(join(tmpdir(), "podcast-media-"));
  try {
    const input = join(cwd, "双轨.mkv");
    execFileSync("ffmpeg", ["-v", "error", "-f", "lavfi", "-i", "sine=duration=1:sample_rate=48000",
      "-f", "lavfi", "-i", "sine=frequency=880:duration=1:sample_rate=48000",
      "-map", "0:a", "-map", "1:a", "-c:a", "pcm_s16le", input]);
    const profile = '(version 1)(allow default)(deny network*)(deny process-exec (subpath "/usr/local") (subpath "/opt"))';
    function call(program, ...args) {
      const result = execFileSync("/usr/bin/sandbox-exec", ["-p", profile, program, ...args], {
        cwd, env: { HOME: cwd, PATH: "/usr/bin:/bin", TMPDIR: cwd }, encoding: "utf8",
      });
      const reply = JSON.parse(result);
      assert.ok(reply.ok, result);
      return reply.result;
    }
    if (matrix) {
      // Run the packaged input path through the sandbox and embedded FFprobe.
      // The synthetic HOME deliberately has no signed models or network.
      mkdirSync(join(cwd, "Downloads"));
      const probe = spawnSync("/usr/bin/sandbox-exec",
        ["-p", profile, cli, "perf", "speech", "--quick", "--input", input],
        { cwd, env: { HOME: cwd, PATH: "/usr/bin:/bin", TMPDIR: cwd }, encoding: "utf8" });
      assert.notEqual(probe.status, 0);
      assert.equal(JSON.parse(probe.stdout).error.code, "PERF_BACKEND");
      assert.deepEqual(readdirSync(join(cwd, "Downloads")), []);
      console.log("ARM matrix: real CLI accepted synthetic input; missing models rejected offline.");
    }
    const agent = call(cli, "agent", "install");
    assert.equal(agent.connected, true);
    assert.ok(agent.cliPath.startsWith(cwd + "/"));
    const project = join(cwd, "测试.podedit");
    const run = (...args) => call(agent.cliPath, "--project", project, ...args);
    call(cli, "--project", project, "project", "create");
    run("asset", "add", "--input", input);
    const asset = ["--asset", "asset-1"];
    const peaks = run("track", "waveform", ...asset, "--stream", "1").peaks;
    assert.equal(peaks.length, 960);
    assert.ok(peaks.some(x => x > 0));
    const cut = run("wave", "delete", ...asset, "--base-revision", "0", "--start-us", "0", "--end-us", "250000");
    assert.equal(cut.sampleCount, 36000);
    const revision = [...asset, "--base-revision", "1"];
    const preview = join(cwd, "preview.wav");
    const output = join(cwd, "output.wav");
    run("wave", "preview", ...revision, "--start-us", "0", "--end-us", "750000", "--output", preview);
    call(cli, "--project", project, "wave", "export", ...revision, "--output", output);
    assert.deepEqual(readFileSync(output), readFileSync(preview));
    assert.ok(readFileSync(output).length >= 36000 * 4);
    const srt = join(cwd, "input.srt");
    writeFileSync(srt, "1\n00:00:00,300 --> 00:00:00,900\n字幕检查\n\n");
    run("track", "import-srt", ...asset, "--stream", "0", "--input", srt);
    assert.match(JSON.stringify(run("track", "read-document", ...asset, "--stream", "0")), /字幕检查/);
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
}

if (import.meta.main) verifyMedia(process.argv[2]);
