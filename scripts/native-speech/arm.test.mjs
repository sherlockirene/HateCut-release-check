import { test, expect } from "vitest";
import { readFileSync } from "node:fs";
test("云端组件准备不读取签名私钥，推理通过后才生成产物", () => {
  const script = readFileSync("scripts/native-speech/arm.sh", "utf8");
  expect(script).toContain("check-worker.mjs");
  expect(script).toContain("package.mjs");
  expect(script).toContain("--unsigned");
});

test("精简目录仅移除可从上游下载的两份标准权重", async () => {
  const { makeLite } = await import("./lite.mjs");
  const { mkdtempSync, writeFileSync, readdirSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const dir = mkdtempSync(join(tmpdir(), "lite-"));
  try {
    for (const name of ["speech-model.int8.onnx.gz", "punctuate-punc.onnx.gz", "speech-align.onnx.gz", "speech.json.sig"]) {
      writeFileSync(join(dir, name), name);
    }
    makeLite(dir, dir + "-lite");
    expect(readdirSync(dir + "-lite").sort()).toEqual(["speech-align.onnx.gz", "speech.json.sig", "upstream.txt"]);
    expect(readdirSync(dir)).toHaveLength(4);
  } finally {
    for (const path of [dir, dir + "-lite"]) rmSync(path, { recursive: true, force: true });
  }
});
