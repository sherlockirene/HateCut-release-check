// Run with a signed local source and a short 16 kHz mono PCM16 Mandarin sample.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createReadStream, mkdtempSync, readFileSync, statSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";

const [cli, source, sample] = process.argv.slice(2).map(p => resolve(p));
const home = mkdtempSync(join(tmpdir(), "podcast-check-"));
const env = { HOME: home, PATH: "/usr/bin:/bin", TMPDIR: home, LC_ALL: "en_US.UTF-8" };
const run = promisify(execFile);
async function call(args, expected) {
  let stdout;
  try {
    ({ stdout } = await run(cli, args, { env, cwd: home, timeout: 180000 }));
  } catch (error) {
    if (!expected) throw error;
    stdout = error.stdout;
  }
  const reply = JSON.parse(stdout);
  assert.equal(reply.error?.code, expected, stdout);
  return reply.result;
}
const project = join(home, "test.podedit");
const edit = (...args) => call(["--project", project, ...args]);
const manage = (op, id, dir, error) =>
  call(["components", op, "--id", id, ...(dir ? ["--input", dir] : [])], error);

let paused, resumed = false;
const server = createServer((req, res) => {
  if (!/^\/(media|speech|punctuate)(-[\w.-]+\.gz|\.json(\.sig)?)$/.test(req.url)) {
    res.writeHead(404).end();
    return;
  }
  console.log(req.url, req.headers.range || "start");
  const file = join(source, req.url);
  const size = statSync(file).size;
  const start = Number(req.headers.range?.match(/^bytes=(\d+)-/)?.[1] ?? 0);
  if (start) {
    resumed = true;
    res.setHeader("Content-Range", `bytes ${start}-${size - 1}/${size}`);
  }
  res.writeHead(start ? 206 : 200, { "Content-Length": size - start, "Accept-Ranges": "bytes" });
  if (!paused && req.url === "/media-ffmpeg.gz") {
    res.write(readFileSync(file).subarray(0, 65536));
    paused = manage("pause", "media");
    return;
  }
  createReadStream(file, { start }).pipe(res);
});
try {
  await new Promise(done => server.listen(0, "127.0.0.1", done));
  const url = "http://127.0.0.1:" + server.address().port;
  await manage("install", "media", url, "COMPONENT_PAUSED");
  await paused;
  const media = await manage("install", "media", url);
  assert.ok(resumed && media.items.find(i => i.id === "media").installed);
  console.log("完整工具暂停和 HTTP 续传通过");
  env.PODCAST_COMPONENT_SOURCE = url;
  const catalog = await call(["components", "catalog"]);
  assert.ok(catalog.items.every(i => i.available?.download && i.available?.bytes));
  console.log("签名目录", catalog.items.map(i => [i.id, i.available.version, i.available.download, i.available.bytes]));
  await edit("project", "create");
  await edit("asset", "add", "--input", sample);
  await edit("speech", "prepare");
  await call(["--project", project, "speech", "run"], "SPEECH_CONFIG");
  const [blocked] = await edit("speech", "status");
  assert.ok(blocked.failed > 0);
  await manage("install", "speech");
  await manage("install", "punctuate");
  await manage("remove", "speech", null, "COMPONENT_DEPENDENCY");
  const info = await manage("inspect", "punctuate", source);
  for (const name of ["punctuate.json", "punctuate.json.sig"]) {
    writeFileSync(join(home, name), readFileSync(join(source, name)));
  }
  writeFileSync(join(home, "punctuate-punc.onnx.gz"), "broken");
  await manage("update", "punctuate", home, "COMPONENT_INVALID");
  const list = await call(["components", "list"]);
  assert.equal(list.items.find(i => i.id === "punctuate").version, info.version);
  await edit("speech", "retry-failed", "--asset", blocked.assetId, "--stream", String(blocked.stream));
  const jobs = await edit("speech", "run");
  assert.ok(jobs[0].done > 0 && !jobs[0].failed, JSON.stringify(jobs));
  const doc = await edit("document", "read");
  assert.ok(doc.charCount > 0);
  console.log("损坏更新回退、离线转写完成", doc.charCount, "字");
  await manage("update", "punctuate", source);
  for (const id of ["punctuate", "speech", "media"]) await manage("remove", id);
  assert.ok((await call(["components", "list"])).items.every(i => !i.installed));
  console.log("更新和移除通过");
} finally {
  server.closeAllConnections();
  server.close();
  rmSync(home, { recursive: true, force: true });
}
