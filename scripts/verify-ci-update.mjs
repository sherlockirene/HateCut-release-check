// Exercise the exact local release verifier without changing its configured key.
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { updateFiles } from "./update-package.mjs";

const [, , file, version] = process.argv;
const { signature, trial, publicKey } = JSON.parse(readFileSync(0, "utf8"));
const archive = readFileSync(file);
const target = { version, arch: "arm64" };
if (trial === null) {
  updateFiles(target, archive, signature, publicKey);
} else {
  assert.throws(() => updateFiles(target, archive, signature, publicKey), "Test key must not match the app");
  const cwd = process.cwd();
  const fixture = mkdtempSync(join(tmpdir(), "updater-trial-"));
  try {
    mkdirSync(join(fixture, "src-tauri"));
    writeFileSync(join(fixture, "src-tauri/tauri.conf.json"),
      JSON.stringify({ plugins: { updater: { pubkey: trial } } }));
    process.chdir(fixture);
    updateFiles(target, archive, signature);
    const changed = Buffer.from(archive);
    changed[0] ^= 1;
    assert.throws(() => updateFiles(target, changed, signature));
    assert.throws(() => updateFiles({ ...target, arch: "x64" }, archive, signature));
    assert.throws(() => updateFiles({ ...target, version: version + ".1" }, archive, signature));
    console.log("Trial signature verified. Rejected by app key, tampered archive, x64 and wrong version.");
  } finally {
    process.chdir(cwd);
    rmSync(fixture, { recursive: true, force: true });
  }
}
