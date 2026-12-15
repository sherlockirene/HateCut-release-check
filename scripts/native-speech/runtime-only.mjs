// Local qualification, not a signed component release. No downloads, no model conversion.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync } from "node:fs";
import { basename, dirname, join, resolve, sep } from "node:path";
import { compileWorker } from "./compile-worker.mjs";
import { nativeArch } from "./manifest.mjs";

const lock = JSON.parse(readFileSync(new URL("./inputs.lock.json", import.meta.url)));
const run = (tool, ...args) => execFileSync("/usr/bin/" + tool, args, { encoding: "utf8" }).trim();
const digest = file => createHash("sha256").update(readFileSync(file)).digest("hex");

export function inputs(arch) {
  assert.ok(Object.hasOwn(lock.architectures, arch), "unsupported target");
  return [lock.architectures[arch], lock.ortHeader, lock.vad];
}

function verifiedCopy(input, output, sha256) {
  assert.ok(lstatSync(input).isFile(), "expected regular source file");
  copyFileSync(input, output);
  assert.equal(digest(output), sha256, "source hash mismatch: " + basename(input));
}

export function prepare(cache, target) {
  assert.equal(process.platform, "darwin");
  const [sdk, ort, vad] = inputs(nativeArch());
  assert.equal(run("uname", "-m"), sdk.cpu, "build natively on the target Mac");
  const root = realpathSync(dirname(resolve(target)));
  const repo = realpathSync(".");
  assert.ok(root !== repo && !root.startsWith(repo + sep), "use an output folder outside this repository");
  const dest = join(root, basename(resolve(target)));
  assert.ok(!existsSync(dest), "use a new output folder");
  const work = mkdtempSync(join(root, ".speech-"));
  const runtime = join(work, "runtime");
  const headers = join(runtime, "experiment");
  const sdkName = basename(sdk.url, ".tar.bz2");
  try {
    mkdirSync(headers, { recursive: true });
    for (const [item, file] of [[sdk, join(work, "sdk.tar.bz2")], [ort, join(headers, "ort.h")],
      [vad, join(runtime, "vad.onnx")]]) {
      verifiedCopy(join(cache, basename(item.url)), file, item.sha256);
    }
    const capi = join(sdkName, "include/sherpa-onnx/c-api/c-api.h");
    run("tar", "-xf", join(work, "sdk.tar.bz2"), "-C", work, capi, join(sdkName, "lib"));
    verifiedCopy(join(work, capi), join(headers, "c-api.h"), sdk.headerSha256);
    const libs = ["libonnxruntime.dylib", "libsherpa-onnx-c-api.dylib"];
    for (const name of libs) {
      const file = join(runtime, name);
      const original = realpathSync(join(work, sdkName, "lib", name));
      assert.ok(original.startsWith(join(work, sdkName, "lib") + sep));
      copyFileSync(original, file);
      assert.equal(run("lipo", "-archs", file), sdk.cpu);
      run("install_name_tool", "-id", "@rpath/" + name, file);
      if (name === libs[1]) {
        run("install_name_tool", "-change", sdk.ortDependency, "@loader_path/" + libs[0], file);
        assert.ok(run("otool", "-L", file).includes("@loader_path/" + libs[0]));
      }
      run("codesign", "--force", "--sign", "-", file);
    }
    compileWorker(runtime, runtime, { ...process.env, MACOSX_DEPLOYMENT_TARGET: sdk.minTarget });
    run("codesign", "--force", "--sign", "-", join(runtime, "podcast-speech"));
    for (const name of [...libs, "podcast-speech"]) {
      const file = join(runtime, name);
      run("codesign", "--verify", "--strict", file);
      assert.equal(run("lipo", "-archs", file), sdk.cpu);
      for (const line of run("otool", "-L", file).split("\n").slice(1)) {
        assert.match(line.trim(), /^(\/System\/Library\/|\/usr\/lib\/|@(?:rpath|loader_path)\/lib(?:sherpa-onnx-c-api|onnxruntime)\.dylib )/);
      }
    }
    // Actual ORT model load (the adapter's built-in VAD self-check).
    execFileSync(join(runtime, "podcast-speech"), ["vad", runtime], { input: "", timeout: 30000 });
    renameSync(runtime, dest);
  } finally { rmSync(work, { recursive: true, force: true }); }
}

if (import.meta.main) {
  const [command, arg, target] = process.argv.slice(2);
  if (command === "list") {
    for (const { url, sha256 } of inputs(arg ?? nativeArch())) console.log(sha256, url);
  } else {
    assert.ok(command === "prepare" && arg && target, "list [x86_64|aarch64] | prepare CACHE NEW_DIR");
    prepare(arg, target);
    console.log(nativeArch(), "运行库与 VAD 自检通过；未构建转写、对齐或标点组件。");
  }
}
