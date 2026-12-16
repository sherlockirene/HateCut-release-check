import { signUpdate } from "./update-package.mjs";
import { verifyMedia } from "./verify-media-mac.mjs";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, renameSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";

const run = (cmd, ...args) => execFileSync(cmd, args, { stdio: "inherit" });
const read = (cmd, ...args) => execFileSync(cmd, args, { encoding: "utf8" }).trim();
const json = path => JSON.parse(readFileSync(path, "utf8"));
const name = json("src-tauri/tauri.conf.json").productName;
const identifier = "com.podcasteditor.desktop";

export function releaseName(version, rustVersion, arch) {
  assert.match(version, /^\d+\.\d+\.\d+(-[\w.-]+)?$/);
  assert.equal(version, rustVersion, "请同步 package.json 和 Cargo.toml 版本");
  assert.ok(["arm64", "x64"].includes(arch));
  return `${name}-${version}-${arch}.dmg`;
}

export function publish(file, output, info, extras = []) {
  mkdirSync(dirname(output), { recursive: true });
  const stage = mkdtempSync(join(dirname(output), ".stage-"));
  try {
    for (const extra of extras) copyFileSync(extra, join(stage, basename(extra)));
    const dmg = basename(file);
    copyFileSync(file, join(stage, dmg));
    const sha256 = createHash("sha256").update(readFileSync(join(stage, dmg))).digest("hex");
    writeFileSync(join(stage, "checksums.txt"), sha256 + "  " + dmg + "\n");
    writeFileSync(join(stage, "manifest.json"),
      JSON.stringify({ ...info, dmg, sha256 }, null, 2) + "\n");
    renameSync(stage, output);
  } finally {
    rmSync(stage, { force: true, recursive: true });
  }
}

export function releaseFlags(env, home) {
  const flags = env.CARGO_ENCODED_RUSTFLAGS ?? (env.RUSTFLAGS || "").split(/\s+/).filter(Boolean).join("\x1f");
  return [flags, "--remap-path-prefix=" + home + "=/build"].filter(Boolean).join("\x1f");
}

export function checkPaths(binary, home) {
  assert.ok(!binary.includes(home + "/") && !/\/Users\/[^/\0]{1,128}\/\.cargo\//.test(binary.toString("latin1")),
    "可执行文件含本机构建路径，已停止打包");
}

function verifyMatrix(bin, digest) {
  const worker = join(bin, "PodcastMedia/podcast-speech");
  assert.equal(read("lipo", "-archs", worker), "arm64");
  run("codesign", "--verify", "--strict", worker);
  checkPaths(readFileSync(worker), homedir());
  assert.equal(createHash("sha256").update(readFileSync(worker)).digest("hex"), digest);
  for (const line of read("otool", "-L", worker).split("\n").slice(1)) {
    assert.match(line.trim(), /^(\/System\/Library\/|\/usr\/lib\/|@rpath\/lib(?:sherpa-onnx-c-api|onnxruntime)\.dylib )/);
  }
  const cli = join(bin, "podcastctl");
  for (const [preset, count] of [["--quick", 6], ["--matrix", 48]]) {
    const check = JSON.parse(read(cli, "perf", "speech", preset, "--check"));
    assert.ok(check.ok && check.result.workerSha256 === digest && check.result.arch === "aarch64");
    assert.equal(check.result.rounds, count);
    assert.equal(check.result.referenceRows, 48);
  }
}

function verify(app, version, arch, matrix, identity = { name, identifier }) {
  run("codesign", "--verify", "--deep", "--strict", "--verbose=2", app);
  const plist = join(app, "Contents/Info.plist");
  const value = key => read("plutil", "-extract", key, "raw", "-o", "-", plist);
  assert.equal(value("CFBundleIdentifier"), identity.identifier);
  assert.equal(value("CFBundleName"), identity.name);
  assert.equal(value("CFBundleShortVersionString"), version);
  if (identity.manual) {
    const registered = spawnSync("plutil", ["-extract", "CFBundleDocumentTypes", "json", "-o", "-", plist],
      { encoding: "utf8" });
    assert.ok(!registered.error && (registered.status === 1 ||
      registered.status === 0 && JSON.stringify(JSON.parse(registered.stdout)) === "[]"),
    "手测包不能注册正式工程文件类型");
  } else {
    assert.equal(value("CFBundleDocumentTypes.0.CFBundleTypeExtensions.0"), "podedit");
  }
  const bin = join(app, "Contents/MacOS");
  for (const exe of [value("CFBundleExecutable"), "podcastctl", "PodcastMedia/ffmpeg", "PodcastMedia/ffprobe"]) {
    const binary = join(bin, exe);
    checkPaths(readFileSync(binary), homedir());
    for (const line of read("otool", "-L", binary).split("\n").slice(1)) {
      assert.match(line.trim(), /^(\/System\/Library\/|\/usr\/lib\/)/, "非系统依赖 " + line);
    }
    if (exe.startsWith("PodcastMedia/")) {
      run("codesign", "--verify", "--strict", binary);
      assert.match(read(binary, "-version"), /version 8\.1\.4 /);
    }
    assert.equal(read("lipo", "-archs", join(bin, exe)), arch === "x64" ? "x86_64" : arch);
  }
  assert.equal(read(join(bin, "podcastctl"), "--version"), "podcastctl " + version);
  if (matrix) verifyMatrix(bin, matrix.digest);
}

export function validateTag(ref, version, arch) {
  assert.equal(arch, "arm64", "内测构建需要 ARM64");
  const match = /^refs\/tags\/v(\d+\.\d+\.\d+)(?:-beta\.[1-9]\d*)?$/.exec(ref);
  assert.equal(match?.[1], version, "标签与源码版本不一致");
  return ref.slice("refs/tags/".length);
}

export function verifyNoCredentialArtifactContext(env) {
  assert.equal(env.GITHUB_ACTIONS, "true");
  assert.equal(env.GITHUB_SERVER_URL, "https://github.com");
  assert.equal(env.GITHUB_EVENT_NAME, "workflow_dispatch");
  assert.equal(env.GITHUB_REF, "refs/heads/main");
  assert.equal(env.HATECUT_ARTIFACT_PUBLIC, "true");
  assert.equal(env.HATECUT_REPO_FORK, "false");
  assert.match(env.GITHUB_SHA, /^[a-f0-9]{40}$/);
  for (const absent of ["HATECUT_RELEASE_BUILD", "HATECUT_RELEASE_CHANNEL", "HATECUT_COMPONENT_REPOSITORY",
    "TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "APPLE_CERTIFICATE", "GH_TOKEN", "GITHUB_TOKEN"]) {
    assert.ok(!Object.hasOwn(env, absent), "验证环境不得配置 " + absent);
  }
}

export function verifyIntelArtifactContext(env, arch) {
  assert.equal(arch, "x64", "Intel 验证包需要 x86_64 工具链");
  verifyNoCredentialArtifactContext(env);
}

export function updateAssets(dmgOnly, sign) {
  return dmgOnly ? [] : sign();
}

export function verifySpeechBuild(js, binary) {
  assert.match(js, /speech_performance/, "缺少语音性能入口");
  assert.ok(js.includes("打开或新建项目时采集性能"), "缺少按工程启用统计的开关");
  assert.doesNotMatch(js, /agent_debug_files|agent_debug_action|project_test_timing/, "含其他开发入口");
  assert.ok(binary.includes("请求耗时含进程通信"), "缺少原生性能报告实现");
}

function release() {
  assert.equal(process.platform, "darwin");
  assert.match(process.version, /^v24\./, "请使用 Node.js 24");
  process.env.PATH += ":" + join(homedir(), ".cargo/bin");
  const { version, packageManager } = json("package.json");
  assert.equal("pnpm@" + read("pnpm", "-v"), packageManager);
  const cargo = ["--locked", "--manifest-path", "src-tauri/Cargo.toml"];
  const metadata = JSON.parse(read("cargo", "metadata", "--format-version=1", "--no-deps", ...cargo));
  const arch = process.arch;
  const armTag = process.argv.includes("--arm64-dmg");
  const intelPreview = process.argv.includes("--intel-artifact");
  const dmgOnly = armTag || intelPreview;
  if (intelPreview) {
    assert.ok(!armTag && !process.argv.includes("--speech-performance"), "验证包不走发布或模型流程");
    verifyIntelArtifactContext(process.env, arch);
  }
  let distribution;
  if (armTag) {
    validateTag(process.env.GITHUB_REF, version, arch);
    distribution = JSON.parse(read("python3", "-B", "scripts/release_channel.py"));
    process.env.HATECUT_RELEASE_BUILD = "1";
  }
  const dmg = releaseName(version, metadata.packages[0].version, arch);
  const output = intelPreview ? resolve("release/intel-preview") : resolve("release", version, arch);
  assert.ok(!existsSync(output), "已有产物，请先移走或提升版本号 " + output);
  run("pnpm", "test");
  const performance = process.argv.includes("--speech-performance");
  delete process.env.PODCAST_ARM_MATRIX_SHA256;
  let matrix;
  if (performance) {
    assert.ok(dmgOnly && process.env.GITHUB_EVENT_NAME === "push", "性能入口仅用于标签构建");
    assert.match(process.env.GITHUB_SHA, /^[a-f0-9]{40}$/);
    process.env.VITE_PODCAST_SPEECH_PERF_PREVIEW = "1";
    const stage = mkdtempSync(join(process.env.RUNNER_TEMP, "matrix-"));
    run("bash", "scripts/native-speech/build-arm-matrix.sh", stage);
    const binary = join(stage, "podcast-speech");
    const digest = createHash("sha256").update(readFileSync(binary)).digest("hex");
    process.env.PODCAST_ARM_MATRIX_SHA256 = digest;
    matrix = { binary, digest };
  } else if (!intelPreview) {
    run("cargo", "test", ...cargo);
  }
  process.env.CI = "true";
  process.env.LC_ALL = "en_US.UTF-8";
  process.env.CARGO_ENCODED_RUSTFLAGS = releaseFlags(process.env, homedir());
  if (intelPreview) process.env.VITE_HATECUT_INTEL_ARTIFACT = "1";
  const features = performance ? ["--features", "speech-perf-preview"] :
    intelPreview ? ["--features", "intel-artifact-preview"] : [];
  const config = distribution?.channel === "public"
    ? ["--config", JSON.stringify({ plugins: { updater: { pubkey: process.env.HATECUT_UPDATER_PUBLIC_KEY } } })] : [];
  run("pnpm", "tauri", "build", "--bundles", "app", ...config, ...features, "--", "--locked");
  if (performance) {
    // Exercise the same non-dev gates after Vite produced the embedded frontend.
    run("cargo", "test", ...cargo, "--features", "speech-perf-preview,tauri/custom-protocol");
    const js = readdirSync("dist", { recursive: true }).filter(file => file.endsWith(".js"))
      .map(file => readFileSync(join("dist", file), "utf8")).join("\n");
    const executable = join(metadata.target_directory, "release/bundle/macos", name + ".app", "Contents/MacOS/podcast-desktop");
    verifySpeechBuild(js, readFileSync(executable));
  }

  packageMac(metadata.target_directory, version, arch, dmg, output, dmgOnly, matrix, distribution, intelPreview);
}

export function packageMac(target, version, arch, dmg, output, dmgOnly = false, matrix = undefined, distribution = undefined, intelPreview = false, preview = undefined) {
  const media = read("bash", "scripts/build-media-mac.sh");
  const work = realpathSync(mkdtempSync(join(tmpdir(), "podcast-release-")));
  const contents = join(work, "contents");
  const mount = join(work, "mount");
  const file = join(work, dmg);
  const identity = preview ?? { identifier, name };
  const manual = preview?.manual === true;
  const releaseCheck = Boolean(preview && !manual);
  const bundle = identity.name + ".app";
  const app = join(contents, bundle);
  let mounted = false;
  try {
    mkdirSync(contents);
    mkdirSync(mount);
    run("ditto", join(target, "release/bundle/macos", bundle), app);
    const tools = join(app, "Contents/MacOS/PodcastMedia");
    mkdirSync(tools);
    if (matrix) copyFileSync(matrix.binary, join(tools, "podcast-speech"));
    const notices = join(app, "Contents/Resources/FFmpeg");
    mkdirSync(notices);
    for (const doc of ["COPYING.LGPLv2.1", "LICENSE.md"]) {
      copyFileSync(join(media, doc), join(notices, doc));
    }
    copyFileSync("scripts/build-media-mac.sh", join(notices, "build-media-mac.sh"));
    for (const tool of ["ffmpeg", "ffprobe"]) {
      copyFileSync(join(media, tool), join(tools, tool));
      run("codesign", "--force", "--sign", "-", join(tools, tool));
    }
    for (const item of [join(app, "Contents/MacOS/podcastctl"), app]) {
      run("codesign", "--force", "--sign", "-", item);
    }
    verify(app, version, arch, matrix, identity);
    if (intelPreview) {
      for (const item of ["ffmpeg-8.1.4.tar.xz", "COPYING.LGPLv2.1", "LICENSE.md"]) {
        copyFileSync(join(media, item), join(contents, item));
      }
      copyFileSync("scripts/build-media-mac.sh", join(contents, "build-media-mac.sh"));
      copyFileSync("LICENSE", join(contents, "HateCut-GPL-3.0.txt"));
      copyFileSync(manual ? "scripts/release-check/MANUAL-PREVIEW.md" : "docs/intel-artifact.md",
        join(contents, manual ? "手测预览说明.md" : "验证包说明.md"));
    } else {
      symlinkSync("/Applications", join(contents, "应用程序"));
      writeFileSync(join(contents, "安装说明.txt"), readFileSync("scripts/install-mac.txt", "utf8").replaceAll("{{productName}}", name));
    }
    run("hdiutil", "create", "-volname", identity.name, "-srcfolder", contents, "-format", "UDZO", file);
    run("hdiutil", "verify", file);
    run("hdiutil", "attach", "-readonly", "-nobrowse", "-mountpoint", mount, file);
    mounted = true;
    verify(join(mount, bundle), version, arch, matrix, identity);
    const cli = join(mount, bundle, "Contents/MacOS/podcastctl");
    assert.match(read(cli, "storage", "--help"), /storage models/);
    assert.match(read(cli, "components", "--help"), /components inspect/);
    if (!releaseCheck) {
      assert.deepEqual(JSON.parse(read(cli, "components", "list")).result.items.map(item => item.id),
        ["speech", "punctuate", "media"]);
    }
    if (intelPreview) run(process.execPath, "scripts/intel-artifact-smoke.mjs", join(mount, bundle),
      ...(releaseCheck ? ["--configured-updater"] : manual ? ["--manual-preview"] : []));
    else verifyMedia(cli, Boolean(matrix));
    run("hdiutil", "detach", mount);
    mounted = false;
    const updates = updateAssets(dmgOnly, () => signUpdate(contents, bundle, work, version, arch));
    if (releaseCheck) {
      assert.ok(intelPreview && dmgOnly);
      const archive = join(work, arch + ".app.tar.gz");
      execFileSync("/usr/bin/tar", ["-czf", archive, "-C", contents, bundle],
        { env: { ...process.env, COPYFILE_DISABLE: "1" } });
      updates.push(archive);
    }
    publish(file, output, { distribution, sourceSha: dmgOnly ? process.env.GITHUB_SHA : undefined, version, arch, identifier: identity.identifier, signing: "ad-hoc", releaseCheck: releaseCheck || undefined, manualPreview: manual || undefined,
      ffmpeg: "8.1.4", intelPreview: intelPreview || undefined, builtAt: new Date().toISOString() },
      [...updates, join(media, "ffmpeg-8.1.4.tar.xz"), "scripts/build-media-mac.sh"]);
    console.log(manual ? "手测预览包已生成" : releaseCheck ? "隔离升级验收包已生成" :
      intelPreview ? "Intel 验证包已生成" : "内测包已生成", join(output, dmg));
  } finally {
    if (mounted) run("hdiutil", "detach", mount);
    rmSync(work, { recursive: true, force: true });
  }
}

if (import.meta.main) release();
