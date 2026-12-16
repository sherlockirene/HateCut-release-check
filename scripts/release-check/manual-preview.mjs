import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { packageMac, releaseFlags, verifyNoCredentialArtifactContext } from "../release-mac.mjs";

const repo = "sherlockirene/HateCut-release-check";
const identity = { name: "HateCut Manual Preview", identifier: "com.hatecut.manualpreview", manual: true };
const { arch, env } = process;
verifyNoCredentialArtifactContext(env);
assert.equal(env.GITHUB_REPOSITORY, repo);
assert.equal(env.GITHUB_REPOSITORY_ID, "1498260482");
assert.equal(env.GITHUB_WORKFLOW_REF, repo + "/.github/workflows/manual-preview.yml@refs/heads/main");
assert.equal(env.GITHUB_ACTOR, "sherlockirene");
assert.equal(env.HATECUT_MANUAL_PREVIEW_BUILD, "1");
assert.equal(env.HATECUT_RELEASE_CHECK_BUILD, undefined);
assert.equal(process.platform, "darwin");
assert.ok(["arm64", "x64"].includes(arch));

const { version } = JSON.parse(readFileSync("package.json", "utf8"));
assert.equal(version, "0.1.17");
env.CARGO_ENCODED_RUSTFLAGS = releaseFlags(env, homedir());
env.VITE_HATECUT_INTEL_ARTIFACT = "1"; // Home-ready test signal only; ordinary launch omits the env flag.
env.VITE_HATECUT_MANUAL_PREVIEW = "1";
const cfg = {
  productName: identity.name,
  identifier: identity.identifier,
  app: { windows: [{ title: identity.name, dragDropEnabled: true, width: 960, height: 660, minWidth: 480, minHeight: 360 }] },
  bundle: { fileAssociations: [] },
};
execFileSync("pnpm", ["tauri", "build", "--config", JSON.stringify(cfg), "--bundles", "app",
  "--features", "intel-artifact-preview", "--", "--locked"], { stdio: "inherit" });
const { target_directory } = JSON.parse(execFileSync("cargo", [
  "metadata", "--locked", "--manifest-path", "src-tauri/Cargo.toml", "--no-deps", "--format-version=1",
], { encoding: "utf8" }));
packageMac(target_directory, version, arch, "HateCut-Manual-Preview-" + version + "-" + arch + ".dmg",
  resolve("release/manual-preview"), true, undefined, undefined, true, identity);
