// Test only: do not import production data, keys or model files.
// The disposable signer exists only in this process. The HTTP server
// exposes exact test filenames, never arbitrary filesystem paths.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { gzipSync, gunzipSync } from "node:zlib";
import { groups, nativeArch, writeManifest } from "../manifest.mjs";

// This fixture supports only the installer's load check. No inference responses.
const stub = `#!/bin/sh
set -eu
case "$1" in
  transcribe) name=model.int8.onnx ;;
  align) name=align.onnx ;;
  vad) name=vad.onnx ;;
  punctuate) name=punc.onnx ;;
  *) exit 2 ;;
esac
test -s "$2/$name"
if read -r request; then exit 3; fi
exit 0
`;

export async function fixture(root, arch) {
  const source = join(root, "source");
  const out = join(root, "stage");
  mkdirSync(source);
  mkdirSync(out);
  const files = new Map();
  const { publicKey, privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
  for (const group of ["speech", "punctuate"]) {
    for (const name of groups[group]) {
      writeFileSync(join(source, name), name === "podcast-speech" ? stub : "fixture:" + name);
    }
    const manifest = await writeManifest(group, "1.0.0", arch, source, out);
    const payloads = groups[group].map(name => group + "-" + name + ".gz");
    const raw = readFileSync(manifest);
    for (const variant of ["good", "wrong-arch", "bad-signature", "changed", "failed-load", "upgrade"]) {
      const base = "/" + variant + "/" + group;
      const meta = JSON.parse(raw);
      if (variant === "wrong-arch") meta.arch = arch === "aarch64" ? "x86_64" : "aarch64";
      if (variant !== "good") meta.version = "1.0.1";
      for (const [i, name] of payloads.entries()) {
        let body = readFileSync(join(out, name));
        if (variant === "changed" && name === "speech-align.onnx.gz") {
          // A valid gzip of the same length with a different decompressed digest.
          const changed = gunzipSync(body);
          changed[0] ^= 1;
          body = gzipSync(changed, { level: 1 });
          assert.equal(body.byteLength, meta.files[i].packed);
        }
        if (variant === "failed-load" && name === "speech-podcast-speech.gz") {
          const failed = Buffer.from("#!/bin/sh\nexit 1\n");
          body = gzipSync(failed, { level: 1 });
          Object.assign(meta.files[i], { size: failed.length, packed: body.length,
            sha256: createHash("sha256").update(failed).digest("hex") });
        }
        files.set("/" + variant + "/" + name, body);
      }
      const bytes = variant === "good" ? raw : Buffer.from(JSON.stringify(meta));
      const signature = sign("sha256", bytes, privateKey);
      if (variant === "bad-signature") signature[0] ^= 1;
      files.set(base + ".json", bytes);
      files.set(base + ".json.sig", signature);
    }
  }
  return { files, pem: publicKey.export({ type: "spki", format: "pem" }) };
}

async function serve(cli) {
  const root = mkdtempSync(join(tmpdir(), "component-proof-"));
  const server = createServer();
  try {
    const { files, pem } = await fixture(root, nativeArch());
    server.on("request", (req, res) => {
      const body = req.method === "GET" && files.get(req.url);
      if (!body) { res.writeHead(404).end(); return; }
      res.writeHead(200, { "Content-Length": body.length }).end(body);
    });
    await new Promise(done => server.listen(0, "127.0.0.1", done));
    const port = server.address().port;
    if (cli) {
      const env = { HOME: root, TMPDIR: root, PATH: "/usr/bin:/bin", NO_PROXY: "127.0.0.1" };
      const run = (...args) => promisify(execFile)(resolve(cli), ["components", ...args], { env, timeout: 15000 });
      await assert.rejects(run("install", "--id", "speech", "--input", "http://127.0.0.1:" + port + "/good"),
        error => JSON.parse(error.stdout).error.code === "COMPONENT_INVALID");
      assert.ok(JSON.parse((await run("list")).stdout).result.models.every(row => !row.installed));
      console.log("CLI 拒收临时签名；未激活任何组件。");
    } else {
      console.log(JSON.stringify({ port, pem }));
      process.stdin.resume();
      await new Promise(done => process.stdin.once("end", done));
    }
  } finally {
    server.closeAllConnections();
    server.close();
    rmSync(root, { recursive: true, force: true });
  }
}

if (import.meta.main) await serve(process.argv[2]);
