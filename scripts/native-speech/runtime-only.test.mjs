import { test, expect } from "vitest";
import { createHash, verify } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { gunzipSync } from "node:zlib";
import { groups, nativeArch } from "./manifest.mjs";
import { inputs, prepare } from "./runtime-only.mjs";
import { fixture } from "./test/fixtures.mjs";

const lock = JSON.parse(readFileSync("scripts/native-speech/inputs.lock.json"));
test("按架构只列出已核实的 SDK、ORT 头和 VAD，不把待审权重加入下载列表", () => {
  expect(() => inputs("other")).toThrow();
  const blocked = Object.values(lock.onHold).map(item => item.url);
  const legacy = readFileSync("scripts/native-speech/arm.sh", "utf8");
  expect(Object.keys(lock.onHold)).toEqual(["sensevoice", "align", "punctuate"]);
  for (const [arch, sdk] of Object.entries(lock.architectures)) {
    const items = inputs(arch);
    expect(items).toEqual([sdk, lock.ortHeader, lock.vad]);
    for (const item of items) {
      expect(item.sha256).toMatch(/^[a-f0-9]{64}$/);
      expect(new URL(item.url).protocol).toBe("https:");
      expect(blocked).not.toContain(item.url);
      if (arch === "aarch64") expect(legacy).toContain(item.sha256);
    }
    expect(sdk.url).toContain(arch === "aarch64" ? "osx-arm64" : "osx-x64");
    expect(readFileSync("scripts/native-speech/compare-asr.sh", "utf8")).toContain(sdk.headerSha256);
  }
});

test("fa-zh 记录区分原权重、解压内容和压缩附件，不把清单条目当下载源", () => {
  const { url, sha256, existingExport: output, model, author, licenseReviewed } = lock.onHold.align;
  const { manifestEntry, archive } = output;
  const recipe = readFileSync("scripts/native-speech/arm.sh", "utf8");
  const notice = readFileSync("scripts/native-speech/NOTICE.md", "utf8").split("\n").find(line => line.includes(model));
  expect(url.endsWith("/model.pt")).toBe(true);
  expect(recipe).toContain(url.slice(0, url.lastIndexOf("/")));
  expect(recipe).toContain("fa-zh/model.pt " + sha256);
  expect(notice).toContain("align.onnx");
  expect(notice).toContain(author);
  expect(notice).toContain(url.split("/").at(-2));
  expect(groups.speech).toContain(manifestEntry.name);
  expect(archive.name).toBe("speech-" + manifestEntry.name + ".gz");
  expect(manifestEntry.packed).toBeGreaterThan(0);
  expect(manifestEntry.size).toBeGreaterThan(manifestEntry.packed);
  const digests = [sha256, manifestEntry.sha256, archive.sha256, output.converterSha256, licenseReviewed.sha256];
  expect(new Set(digests).size).toBe(digests.length);
  for (const hash of digests) expect(hash).toMatch(/^[a-f0-9]{64}$/);
  expect(archive).not.toHaveProperty("url");
});

test.runIf(process.platform === "darwin")("归档摘要不匹配时不解压、不留下输出目录", () => {
  const root = mkdtempSync(join(tmpdir(), "bad-sdk-"));
  try {
    const output = join(root, "runtime");
    writeFileSync(join(root, basename(inputs(nativeArch())[0].url)), "synthetic invalid SDK");
    expect(() => prepare(root, output)).toThrow(/source hash mismatch/);
    expect(existsSync(output)).toBe(false);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

for (const arch of ["x86_64", "aarch64"]) {
  test(arch + " 清单可重建、签名正确、压缩与解压长度和摘要匹配", async () => {
    const root = mkdtempSync(join(tmpdir(), "test-components-"));
    try {
      for (const dir of ["a", "b"]) mkdirSync(join(root, dir));
      const { files, pem } = await fixture(join(root, "a"), arch);
      const other = await fixture(join(root, "b"), arch);
      for (const id of ["speech", "punctuate"]) {
        const prefix = "/good/" + id;
        const bytes = files.get(prefix + ".json");
        expect(bytes).toEqual(other.files.get(prefix + ".json"));
        const sig = files.get(prefix + ".json.sig");
        expect(verify("sha256", bytes, pem, sig)).toBe(true);
        expect(verify("sha256", bytes, other.pem, sig)).toBe(false);
        const manifest = JSON.parse(bytes);
        expect(manifest.arch).toBe(arch);
        expect(manifest.files.map(item => item.name)).toEqual(groups[id]);
        for (const row of manifest.files) {
          const name = prefix + "-" + row.name + ".gz";
          const packed = files.get(name);
          expect(packed).toEqual(other.files.get(name));
          expect(packed.length).toBe(row.packed);
          const data = gunzipSync(packed);
          expect(data.length).toBe(row.size);
          expect(createHash("sha256").update(data).digest("hex")).toBe(row.sha256);
        }
      }
    } finally { rmSync(root, { recursive: true, force: true }); }
  });
}
