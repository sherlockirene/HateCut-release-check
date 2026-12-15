import { updateFiles } from "./update-package.mjs";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, lstatSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { parseEnv } from "node:util";
import semver from "semver";
import { releaseName } from "./release-mac.mjs";

const bucket = process.env.HATECUT_OSS_BUCKET;
const region = "oss-cn-hangzhou";
const root = "podcast-desktop/releases";
const url = key => "https://" + bucket + "." + region + ".aliyuncs.com/" + key.split("/").map(encodeURIComponent).join("/");
const hash = body => createHash("sha256").update(body).digest("hex");

export function prepare(version, arch, base = "release") {
  assert.ok(bucket && /^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$/.test(bucket), "请配置 HATECUT_OSS_BUCKET");
  assert.ok(semver.valid(version));
  const dmg = releaseName(version, version, arch);
  const dir = join(base, version, arch);
  const read = name => {
    const path = join(dir, name);
    assert.ok(lstatSync(path).isFile(), "需要常规文件 " + name);
    return readFileSync(path);
  };
  const manifest = read("manifest.json");
  const info = JSON.parse(manifest);
  for (const [key, value] of Object.entries({ version, arch, dmg, identifier: "com.podcasteditor.desktop",
    signing: "ad-hoc", ffmpeg: "8.1.4" })) assert.equal(info[key], value, "清单不匹配 " + key);
  assert.deepEqual(Object.keys(info).sort(), ["arch", "builtAt", "dmg", "ffmpeg", "identifier", "sha256", "signing", "version"]);
  assert.equal(new Date(info.builtAt).toISOString(), info.builtAt);
  const body = read(dmg);
  assert.ok(body.length && hash(body) === info.sha256, "DMG 校验失败");
  const checks = read("checksums.txt");
  assert.equal(checks.toString(), info.sha256 + "  " + dmg + "\n");
  const script = read("build-media-mac.sh");
  assert.ok(script.equals(readFileSync("scripts/build-media-mac.sh")));
  const source = read("ffmpeg-8.1.4.tar.xz");
  assert.equal(hash(source), script.toString().match(/^expected=([a-f0-9]{64})$/m)?.[1]);
  const prefix = root + "/v" + version + "/" + arch + "/";
  const files = [[dmg, body], ["checksums.txt", checks], ["manifest.json", manifest],
    ["build-media-mac.sh", script], ["ffmpeg-8.1.4.tar.xz", source]]
    .map(([name, body]) => ({ key: prefix + name, body }));
  const archive = arch + ".app.tar.gz";
  let updater;
  if (existsSync(join(dir, archive)) || existsSync(join(dir, archive + ".sig"))) {
    const signed = updateFiles(info, read(archive), read(archive + ".sig").toString());
    files.push({ key: prefix + signed.name, body: signed.body });
    updater = { url: url(prefix + signed.name), signature: signed.signature, bytes: signed.body.length };
  }
  const date = new Date(info.builtAt).toISOString().slice(0, 10);
  const changes = JSON.parse(readFileSync("scripts/release-notes.json", "utf8"))[version]
    ?? ["macOS 内测版 " + version + "（临时签名，未经 Apple 公证）"];
  return {
    files, index: root + "/metadata-" + arch + ".json",
    metadata: { version, arch, date, changelog: changes, releases: [{ version, date, changes }],
      mac: { updater, url: url(prefix + dmg), fileSize: (body.length / 1048576).toFixed(1) + " MB",
        sha256: info.sha256, bytes: body.length, sourceUrl: url(prefix + "ffmpeg-8.1.4.tar.xz") } },
  };
}

export async function distribute({ files, index, metadata }, store) {
  const previous = await store.read(index);
  if (previous) {
    const old = JSON.parse(previous);
    assert.equal(old.arch, metadata.arch);
    assert.ok(semver.gte(metadata.version, old.version), "拒绝降级");
    if (metadata.releases && Array.isArray(old.releases)) {
      metadata = { ...metadata, releases: [...metadata.releases,
        ...old.releases.filter(item => item.version !== metadata.version)] };
    }
  }
  const next = Buffer.from(JSON.stringify(metadata, null, 2) + "\n");
  if (previous && semver.eq(JSON.parse(previous).version, metadata.version)) {
    assert.ok(previous.equals(next), "同版本索引冲突");
  }
  for (const { key, body } of files) {
    const existing = await store.read(key);
    if (existing) assert.ok(existing.equals(body), "发布对象冲突 " + key);
    else await store.put(key, body, true);
    assert.ok(body.equals(await store.download(key)), "下载校验失败 " + key);
  }
  if (!previous?.equals(next)) {
    assert.deepEqual(await store.read(index), previous, "索引已变化，请重试");
    await store.put(index, next, !previous);
  }
  assert.ok(next.equals(await store.download(index)), "索引已写入，公开回读失败，请复核");
}

async function ossStore() {
  const env = { ...(existsSync(".env.release") ? parseEnv(readFileSync(".env.release", "utf8")) : {}), ...process.env };
  assert.ok(env.OSS_ACCESS_KEY_ID && env.OSS_ACCESS_KEY_SECRET, "缺少 OSS 凭据，请配置 .env.release");
  const { default: OSS } = await import("ali-oss");
  const client = new OSS({ bucket, region, secure: true, authorizationV4: true,
    accessKeyId: env.OSS_ACCESS_KEY_ID, accessKeySecret: env.OSS_ACCESS_KEY_SECRET,
    stsToken: env.OSS_STS_TOKEN, timeout: 120000 });
  return {
    async read(key) {
      try { return (await client.get(key)).content; }
      catch (error) {
        if (error.code === "NoSuchKey") return undefined;
        throw error;
      }
    },
    async put(key, body, createOnly) {
      const headers = { "Cache-Control": key.startsWith(root + "/metadata-") ? "no-cache" : "max-age=31536000, immutable" };
      if (createOnly) headers["x-oss-forbid-overwrite"] = "true";
      await client.put(key, body, { headers });
    },
    async download(key) {
      const response = await fetch(url(key), { redirect: "error", cache: "no-store", signal: AbortSignal.timeout(120000) });
      assert.ok(response.ok, "公开下载失败 " + response.status + " " + key);
      return Buffer.from(await response.arrayBuffer());
    },
  };
}

if (import.meta.main) {
  try {
    const args = process.argv.slice(2);
    assert.ok(!args.length || (args.length === 1 && args[0] === "--upload"), "仅支持 --upload");
    const plan = prepare(JSON.parse(readFileSync("package.json")).version, process.arch);
    for (const file of plan.files) console.log(file.key, file.body.length, hash(file.body));
    console.log(url(plan.index), JSON.stringify(plan.metadata, null, 2));
    if (args.length) {
      await distribute(plan, await ossStore());
      console.log("上传和公开下载校验成功");
    } else console.log("仅本地预演，未上传");
  } catch (error) {
    console.error(error.code && error.code !== "ERR_ASSERTION" ? error.code : error.message);
    process.exitCode = 1;
  }
}
