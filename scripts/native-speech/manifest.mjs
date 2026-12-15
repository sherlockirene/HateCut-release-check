// Common v1 wire format. Callers sign these exact UTF-8 bytes, never a reserialized object.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream, lstatSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pipeline } from "node:stream/promises";
import { createGzip } from "node:zlib";

export const groups = {
  speech: ["podcast-speech", "libonnxruntime.dylib", "libsherpa-onnx-c-api.dylib",
    "model.int8.onnx", "tokens.txt", "align.onnx", "vad.onnx"],
  punctuate: ["punc.onnx"],
  media: ["ffmpeg", "ffprobe", "COPYING.LGPLv2.1", "LICENSE.md"],
};

export function nativeArch() {
  const arch = { x64: "x86_64", arm64: "aarch64" }[process.arch];
  assert.ok(arch, "unsupported component architecture");
  return arch;
}

export async function writeManifest(id, version, arch, build, output) {
  assert.ok(Object.hasOwn(groups, id) && ["x86_64", "aarch64"].includes(arch));
  const files = [];
  for (const name of groups[id]) {
    const file = join(build, name);
    const info = lstatSync(file);
    assert.ok(info.isFile() && info.size > 0, "invalid component input: " + name);
    const hash = createHash("sha256");
    const stream = createReadStream(file);
    stream.on("data", chunk => hash.update(chunk));
    const packed = join(output, id + "-" + name + ".gz");
    await pipeline(stream, createGzip({ level: 1 }), createWriteStream(packed));
    files.push({ name, size: info.size, packed: statSync(packed).size, sha256: hash.digest("hex") });
  }
  const manifest = join(output, id + ".json");
  writeFileSync(manifest, JSON.stringify({ id, version, arch, files }));
  return manifest;
}
