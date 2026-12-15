// Build a local component source. Keep weights and signing keys outside git.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { compileWorker } from "./compile-worker.mjs";
import { groups, nativeArch, writeManifest } from "./manifest.mjs";

const [input, output, key, version, media] = process.argv.slice(2);
if (!input || !output || !key || !version) throw Error("需要输入目录、输出目录、签名私钥、版本号和可选媒体目录");
const run = (cmd, ...args) => execFileSync(cmd, args, { stdio: "inherit" });
const build = resolve(output, "build");
mkdirSync(build, { recursive: true });
compileWorker(input, build);
async function bundle(id, root) {
  for (const name of groups[id]) {
    const file = join(build, name);
    if (name !== "podcast-speech") copyFileSync(join(root, name), file);
    if (["ffmpeg", "ffprobe", "podcast-speech"].includes(name) || name.endsWith(".dylib")) {
      run("codesign", "--force", "--sign", "-", file);
    }
  }
  const manifest = await writeManifest(id, version, nativeArch(), build, output);
  if (key !== "--unsigned") run("/usr/bin/openssl", "dgst", "-sha256", "-sign", key, "-out", manifest + ".sig", manifest);
}
await bundle("speech", input);
await bundle("punctuate", input);
if (media) await bundle("media", media);
