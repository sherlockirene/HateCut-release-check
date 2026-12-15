import { execFileSync } from "node:child_process";
import { createHash, verify } from "node:crypto";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";

export function updateFiles({ version, arch }, body, signature, publicKey) {
  const name = arch + ".app.tar.gz";
  const lines = text => Buffer.from(text, "base64").toString("utf8").split("\n");
  const [, payload, trusted, global] = lines(signature);
  assert.ok(trusted?.startsWith("trusted comment: ") && global, "升级包签名格式无效");
  const comment = trusted.slice("trusted comment: ".length);
  assert.ok(comment.split("\t").includes("version:" + version) &&
    comment.split("\t").includes("file:" + name), "升级包签名版本或架构不匹配");
  const pub = Buffer.from(lines(publicKey ?? JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).plugins.updater.pubkey)[1], "base64");
  const key = { format: "der", type: "spki",
    key: Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), pub.subarray(10)]) };
  const sig = Buffer.from(payload, "base64").subarray(10);
  assert.ok(verify(null, createHash("blake2b512").update(body).digest(), key, sig) &&
    verify(null, Buffer.concat([sig, Buffer.from(comment)]), key, Buffer.from(global, "base64")), "升级包签名验证失败");
  return { name, body, signature: signature.trim() };
}

export function signUpdate(dir, bundle, work, version, arch) {
  const file = join(work, arch + ".app.tar.gz");
  execFileSync("/usr/bin/tar", ["-czf", file, "-C", dir, bundle],
    { env: { ...process.env, COPYFILE_DISABLE: "1" } });
  const key = process.env.PODCAST_UPDATE_KEY || join(homedir(), ".tauri/podcast-desktop.key");
  execFileSync("pnpm", ["tauri", "signer", "sign", "-f", key, "--app-version", version, file], {
    env: { TAURI_SIGNING_PRIVATE_KEY_PASSWORD: "", ...process.env }, stdio: ["ignore", "ignore", "inherit"],
  });
  updateFiles({ version, arch }, readFileSync(file), readFileSync(file + ".sig", "utf8"));
  return [file, file + ".sig"];
}
