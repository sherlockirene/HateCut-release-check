import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { updateFiles } from "../update-package.mjs";

const [version, arch, archive, signature] = process.argv.slice(2);
const key = readFileSync(new URL("updater.pub", import.meta.url), "utf8").trim();
const body = readFileSync(archive);
const sig = readFileSync(signature, "utf8");
updateFiles({ version, arch }, body, sig, key);
assert.throws(() => updateFiles({ version: "0.0.0", arch }, body, sig, key));
assert.throws(() => updateFiles({ version, arch: arch === "x64" ? "arm64" : "x64" }, body, sig, key));
const offset = Math.floor(body.length / 2);
body[offset] ^= 1;
assert.throws(() => updateFiles({ version, arch }, body, sig, key));
console.log(`Verified signature binding to ${arch} / ${version}; wrong version, arch and modified archive rejected.`);
