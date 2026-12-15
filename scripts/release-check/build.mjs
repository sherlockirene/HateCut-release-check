import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { packageMac, releaseFlags, verifyNoCredentialArtifactContext } from "../release-mac.mjs";

const [version] = process.argv.slice(2);
const identity = { name: "HateCut Release Check", identifier: "com.hatecut.releasecheck" };
assert.ok(["0.1.1701", "0.1.1702"].includes(version));
assert.equal(process.platform, "darwin");
assert.ok(["x64", "arm64"].includes(process.arch));
verifyNoCredentialArtifactContext(process.env);
const repo = "sherlockirene/HateCut-release-check";
assert.equal(process.env.GITHUB_REPOSITORY, repo);
assert.equal(process.env.GITHUB_REPOSITORY_ID, "1498260482");
assert.equal(process.env.GITHUB_ACTOR, repo.split("/")[0]);
assert.equal(process.env.GITHUB_WORKFLOW_REF, repo + "/.github/workflows/intel-release-check.yml@refs/heads/main");
assert.equal(process.env.HATECUT_REPO_PRIVATE, "false");
assert.equal(process.env.HATECUT_RELEASE_CHECK_BUILD, "1");
const run = (cmd, ...args) => execFileSync(cmd, args, { stdio: "inherit" });
const output = resolve("release/release-check");
assert.ok(!existsSync(output));
const changeVersion = (file, pattern) => {
  const old = readFileSync(file, "utf8");
  const changed = old.replace(pattern, (_whole, prefix) => prefix + version + '"');
  assert.notEqual(old, changed, "missing base version in " + file);
  writeFileSync(file, changed);
};
// Only the disposable Actions checkout gets these version stamps.
changeVersion("package.json", /("version": ")0\.1\.17"/);
changeVersion("src-tauri/Cargo.toml", /(^version = ")0\.1\.17"/m);
changeVersion("src-tauri/Cargo.lock", /(name = "podcast-desktop"\nversion = ")0\.1\.17"/);

process.env.CARGO_ENCODED_RUSTFLAGS = releaseFlags(process.env, homedir());
process.env.VITE_HATECUT_INTEL_ARTIFACT = "1";
const pubkey = readFileSync(new URL("updater.pub", import.meta.url), "utf8").trim();
assert.match(pubkey, /^[a-zA-Z0-9+/]{64,2046}={0,2}$/);
const cfg = {
  productName: identity.name,
  identifier: identity.identifier,
  app: { windows: [{
    title: identity.name, dragDropEnabled: true, width: 960, height: 660, minWidth: 480, minHeight: 360,
  }] },
  bundle: { fileAssociations: [{
    ext: ["podedit"], name: "HateCut release check project", role: "Editor", rank: "Alternate",
    exportedType: { identifier: identity.identifier + ".project", conformsTo: ["public.database"] },
  }] },
  plugins: { updater: { pubkey, requireSignedVersion: true } },
};
run("pnpm", "tauri", "build", "--config", JSON.stringify(cfg), "--bundles", "app",
  "--features", "intel-artifact-preview", "--", "--locked");
const { target_directory } = JSON.parse(execFileSync("cargo",
  ["metadata", "--locked", "--manifest-path", "src-tauri/Cargo.toml", "--no-deps", "--format-version=1"],
  { encoding: "utf8" }));
packageMac(target_directory, version, process.arch, `HateCut-TEST-${version}-${process.arch}.dmg`,
  output, true, undefined, undefined, true, identity);
