import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash, verify } from "node:crypto";
import { createReadStream, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync, copyFileSync } from "node:fs";
import { join, resolve, sep } from "node:path";
import { createGunzip } from "node:zlib";
import { pipeline } from "node:stream/promises";

export function filesFor({ id, available }, manifest) {
  assert.ok(available, id + " 组件检查失败");
  assert.equal(manifest.id, id);
  assert.equal(manifest.version, available.version);
  assert.equal(manifest.files.reduce((n, f) => n + f.size, 0), available.bytes);
  assert.equal(manifest.files.reduce((n, f) => n + f.packed, 0), available.download);
  return manifest.files.map(({ name }) => {
    assert.match(name, /^[a-zA-Z0-9][\w.-]*$/);
    return id + "-" + name + ".gz";
  });
}

async function stage(cli, input, destination) {
  assert.ok(cli && input && destination, "需要 podcastctl、组件目录和输出根目录");
  const source = realpathSync(input);
  const catalog = JSON.parse(execFileSync(resolve(cli), ["components", "catalog", "--input", source])).result;
  assert.deepEqual(catalog.items.map(i => i.id), ["speech", "punctuate", "media"]);
  const key = readFileSync("src-tauri/src/components-public.pem");
  mkdirSync(destination, { recursive: true });
  const root = realpathSync(destination);
  assert.ok(!(root + sep).startsWith(realpathSync(".") + sep), "输出目录必须位于项目外");
  const target = join(root, process.arch);
  const tmp = mkdtempSync(join(root, ".stage-"));
  try {
    for (const item of catalog.items) {
      const file = item.id + ".json";
      const data = readFileSync(join(source, file));
      const signature = readFileSync(join(source, file + ".sig"));
      assert.ok(verify("sha256", data, key, signature), file + " 签名错误");
      const manifest = JSON.parse(data);
      assert.equal(manifest.arch, { x64: "x86_64", arm64: "aarch64" }[process.arch]);
      const names = filesFor(item, manifest);
      for (const [index, name] of names.entries()) {
        const entry = manifest.files[index];
        const path = join(source, name);
        assert.ok(lstatSync(path).isFile());
        const copy = join(tmp, name);
        copyFileSync(path, copy);
        assert.equal(lstatSync(copy).size, entry.packed);
        const hash = createHash("sha256");
        let size = 0;
        await pipeline(createReadStream(copy), createGunzip(), async chunks => {
          for await (const chunk of chunks) {
            size += chunk.length;
            assert.ok(size <= entry.size);
            hash.update(chunk);
          }
        });
        assert.equal(size, entry.size);
        assert.equal(hash.digest("hex"), entry.sha256);
      }
      writeFileSync(join(tmp, file), data);
      writeFileSync(join(tmp, file + ".sig"), signature);
      console.log(item.id, manifest.version, item.available.download, item.available.bytes);
    }
    renameSync(tmp, target);
    console.log("本地分发目录", target);
  } finally { rmSync(tmp, { recursive: true, force: true }); }
}
if (import.meta.main) await stage(...process.argv.slice(2));
