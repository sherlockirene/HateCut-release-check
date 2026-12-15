import { test } from "vitest";
import assert from "node:assert/strict";
import { releaseName, publish } from "./release-mac.mjs";
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

test("按版本和架构命名，阻止错版和不支持的平台", () => {
  for (const arch of ["arm64", "x64"]) {
    assert.equal(releaseName("0.1.0", "0.1.0", arch), `${JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).productName}-0.1.0-${arch}.dmg`);
  }
  assert.throws(() => releaseName("0.2.0", "0.1.0", "arm64"));
  assert.throws(() => releaseName("0.1.0", "0.1.0", "ia32"));
});

test("校验清单对应真实文件，重复发布不能覆盖旧包", () => {
  const dir = mkdtempSync(join(tmpdir(), "release-"));
  try {
    const file = join(dir, "test.dmg");
    writeFileSync(file, "abc");
    const output = join(dir, "out");
    publish(file, output, { version: "0.1.0" });
    const hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert.equal(readFileSync(join(output, "checksums.txt"), "utf8"), hash + "  test.dmg\n");
    assert.equal(JSON.parse(readFileSync(join(output, "manifest.json"))).sha256, hash);
    writeFileSync(file, "changed");
    assert.throws(() => publish(file, output, {}));
    assert.equal(readFileSync(join(output, "test.dmg"), "utf8"), "abc");
  } finally {
    rmSync(dir, { recursive: true });
  }
});

test("内测版保留 FFmpeg 对应源码和构建说明", () => {
  const dir = mkdtempSync(join(tmpdir(), "release-"));
  try {
    const file = join(dir, "test.dmg");
    const archive = join(dir, "ffmpeg.tar.xz");
    writeFileSync(file, "dmg");
    writeFileSync(archive, "source");
    const output = join(dir, "out");
    publish(file, output, {}, [archive]);
    assert.equal(readFileSync(join(output, "ffmpeg.tar.xz"), "utf8"), "source");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("发布编译保留参数，拒绝可执行文件中的本机用户路径", async () => {
  const { releaseFlags, checkPaths } = await import("./release-mac.mjs");
  const home = "/Users/Build User";
  assert.deepEqual(releaseFlags({ RUSTFLAGS: "-C opt-level=3" }, home).split("\x1f"),
    ["-C", "opt-level=3", "--remap-path-prefix=/Users/Build User=/build"]);
  assert.throws(() => checkPaths(Buffer.from("/Users/another/.cargo/registry/a"), home), /构建路径/);
  assert.throws(() => checkPaths(Buffer.from(home + "/Documents/demo"), home), /构建路径/);
  checkPaths(Buffer.from("/build/.cargo/registry/a"), home);
});

test("ARM64 标签构建校验版本，跳过升级签名", async () => {
  const { validateTag, updateAssets } = await import("./release-mac.mjs");
  for (const tag of ["v0.1.5", "v0.1.5-beta.1"]) {
    assert.equal(validateTag("refs/tags/" + tag, "0.1.5", "arm64"), tag);
  }
  for (const ref of ["refs/heads/main", "refs/tags/v0.1.6", "refs/tags/v0.1.5-beta.x"]) {
    assert.throws(() => validateTag(ref, "0.1.5", "arm64"));
  }
  assert.throws(() => validateTag("refs/tags/v0.1.5", "0.1.5", "x64"));
  assert.deepEqual(updateAssets(true, () => assert.fail()), []);
  assert.deepEqual(updateAssets(false, () => ["signed"]), ["signed"]);
});

test("候选包同时校验前端统计入口、开发工具隔离及原生统计逻辑", async () => {
  const { verifySpeechBuild } = await import("./release-mac.mjs");
  const js = 'invoke("speech_performance"); "打开或新建项目时采集性能"';
  const binary = Buffer.from("请求耗时含进程通信");
  verifySpeechBuild(js, binary);
  for (const invalid of ["", "speech_performance", js + "agent_debug_files", js + "agent_debug_action", js + "project_test_timing"]) {
    assert.throws(() => verifySpeechBuild(invalid, binary));
  }
  assert.throws(() => verifySpeechBuild(js, Buffer.from("speech_performance")));
});

test("Intel 验证包只接受手动公开主分支运行，拒绝发布和密钥设置", async () => {
  const { verifyIntelArtifactContext } = await import("./release-mac.mjs");
  const env = {
    GITHUB_ACTIONS: "true", GITHUB_SERVER_URL: "https://github.com", GITHUB_EVENT_NAME: "workflow_dispatch",
    GITHUB_REF: "refs/heads/main", HATECUT_ARTIFACT_PUBLIC: "true", HATECUT_REPO_FORK: "false", GITHUB_SHA: "a".repeat(40),
  };
  assert.doesNotThrow(() => verifyIntelArtifactContext(env, "x64"));
  assert.throws(() => verifyIntelArtifactContext(env, "arm64"));
  for (const patch of [{ GITHUB_EVENT_NAME: "push" }, { GITHUB_REF: "refs/tags/v0.1.17" },
    { HATECUT_REPO_FORK: "true" }, { HATECUT_ARTIFACT_PUBLIC: "false" },
    { HATECUT_RELEASE_BUILD: "1" }, { HATECUT_COMPONENT_REPOSITORY: "example/repository" },
    { TAURI_SIGNING_PRIVATE_KEY: "synthetic-blocked-key" }]) {
    assert.throws(() => verifyIntelArtifactContext({ ...env, ...patch }, "x64"));
  }
});
