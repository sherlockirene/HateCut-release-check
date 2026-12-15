// Node 24, installed headless Chromium, current repo and podcastctl. No dev server.
// node scripts/benchmark-editor-click.mjs --cli src-tauri/target/release/podcastctl --samples 20
import { build } from "vite";
import { parseArgs } from "node:util";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { setTimeout as wait } from "node:timers/promises";
import { checkDiagnostics } from "./editor-click/diagnostics.mjs";
import { groups, summary } from "./editor-click/report.mjs";
import { fixture } from "./editor-click/fixture.mjs";
import { install, probes } from "./editor-click/probe.mjs";

const { values } = parseArgs({ options: {
  cli: { type: "string", default: "src-tauri/target/release/podcastctl" },
  chrome: { type: "string", default: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" },
  samples: { type: "string", default: "20" },
  tail: { type: "boolean", default: false },
  "check-diagnostics": { type: "boolean", default: false },
  "measure-polls": { type: "boolean", default: false },
  "check-selection": { type: "boolean", default: false },
} });
const samples = Number(values.samples);
assert.ok(Number.isInteger(samples) && samples >= 1 && samples <= 24);
const cli = realpathSync(values.cli);
const chrome = realpathSync(values.chrome);
const root = mkdtempSync(join(tmpdir(), "podcast-editor-click-"));
const dist = join(root, "dist");
const origin = "http://127.0.0.1:37917"; // virtual only: no listening socket
const now = () => performance.now();

async function browser() {
  const child = spawn(chrome, [
    "--headless=new", "--remote-debugging-pipe", "--disable-sync", "--no-first-run",
    "--no-default-browser-check", "--disable-background-networking", "--disable-extensions",
    "--disable-component-update", "--disable-default-apps", "--disable-notifications",
    "--disable-gpu", "--no-startup-window", "--user-data-dir=" + join(root, "profile"),
  ], { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });
  const exited = once(child, "exit");
  let id = 0, sessionId, buffer = "", packet, trigger, error;
  const pending = new Map();
  function send(method, params = {}) {
    return new Promise((resolve, reject) => {
      if (child.exitCode !== null) return reject(Error("Browser exited"));
      const token = ++id;
      const timer = setTimeout(() => reject(Error(method + " timeout")), 30000);
      pending.set(token, ({ error, result }) => {
        clearTimeout(timer);
        if (error) reject(Error(error.message));
        else resolve(result);
      });
      child.stdio[3].write(JSON.stringify({ id: token, method, params, sessionId }) + "\0");
    });
  }
  async function serve({ requestId, request }) {
    const url = new URL(request.url);
    const name = url.pathname === "/" ? "index.html" : url.pathname.slice(1);
    if (url.origin !== origin || !/^(_fixture|index\.html|assets\/[a-zA-Z0-9._-]+\.(?:js|css))$/.test(name)) {
      return send("Fetch.failRequest", { requestId, errorReason: "BlockedByClient" });
    }
    const value = name === "_fixture" ? "application/octet-stream"
      : name === "index.html" ? "text/html; charset=utf-8"
        : name.endsWith(".css") ? "text/css" : "application/javascript";
    const bytes = name === "_fixture" ? packet.data : readFileSync(join(dist, name));
    return send("Fetch.fulfillRequest", { requestId, responseCode: 200,
      responseHeaders: [{ name: "Content-Type", value }], body: bytes.toString("base64") });
  }
  child.stdio[4].setEncoding("utf8");
  child.stdio[4].on("data", data => {
    buffer += data;
    let index;
    while ((index = buffer.indexOf("\0")) !== -1) {
      const event = JSON.parse(buffer.slice(0, index));
      buffer = buffer.slice(index + 1);
      if (event.id) {
        pending.get(event.id)?.(event);
        pending.delete(event.id);
      } else if (event.method === "Runtime.bindingCalled") {
        trigger?.(event.params.payload);
      } else if (event.method === "Fetch.requestPaused") {
        serve(event.params).catch(e => { error = e; });
      } else if (event.method === "Runtime.exceptionThrown") {
        error = Error(event.params.exceptionDetails.exception?.description ?? "Exception");
      }
    }
  });
  async function run(expression) {
    if (error) throw error;
    const { result, exceptionDetails } = await send("Runtime.evaluate",
      { expression, returnByValue: true, awaitPromise: true });
    if (exceptionDetails) throw Error(exceptionDetails.exception?.description ?? "Evaluation error");
    return result.value;
  }
  async function poll(expression, limit = 20000) {
    const start = now();
    while (now() - start < limit) {
      const value = await run(expression);
      if (value) return value;
      await wait(35);
    }
    throw Error("Timeout " + expression + " " + JSON.stringify(await run("testEditor.debug()")));
  }
  async function stage(next) {
    packet = next;
    await run("testEditor.stage(" + JSON.stringify(next.meta) + ")");
    packet = undefined;
  }
  async function open(initial, diagnostics = false) {
    const { targetId } = await send("Target.createTarget", { url: "about:blank" });
    sessionId = (await send("Target.attachToTarget", { targetId, flatten: true })).sessionId;
    await send("Emulation.setFocusEmulationEnabled", { enabled: true });
    await send("Page.bringToFront");
    await send("Runtime.enable");
    await send("Page.enable");
    await send("Performance.enable");
    await send("Runtime.addBinding", { name: "externalClick" });
    await send("Emulation.setDeviceMetricsOverride",
      { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
    await send("Fetch.enable", { patterns: [{ urlPattern: "*" }] });
    await send("Page.addScriptToEvaluateOnNewDocument", { source: "(" + install.toString() + ")()" });
    await send("Page.navigate", { url: origin + "/" });
    await poll('!!document.querySelector(".project-new")');
    await stage(initial);
    if (diagnostics) await checkDiagnostics({ send, run, poll }, false);
    await run('document.querySelector(".project-new").nextElementSibling.click()');
    await poll("testEditor.ready()", 45000);
    await wait(250);
    if (diagnostics) await checkDiagnostics({ send, run, poll }, true);
    return async () => {
      sessionId = undefined;
      await send("Target.closeTarget", { targetId });
    };
  }
  async function metrics() {
    const { metrics } = await send("Performance.getMetrics");
    return Object.fromEntries(metrics.map(({ name, value }) => [name, value]));
  }
  async function sample(kind, phase) {
    const point = await run('testEditor.prepare("' + kind + '",' + values.tail + ')');
    await wait(65);
    // Align host and renderer monotonic clocks with the shortest of five idle RTTs.
    let clock;
    for (let i = 0; i < 5; i++) {
      const t = now();
      const page = await run("performance.now()");
      const rtt = now() - t;
      if (!clock || clock.rtt > rtt) clock = { rtt, offset: page - t - rtt / 2 };
    }
    const before = await metrics();
    let start, clicks;
    trigger = () => {
      start = now() + clock.offset;
      clicks = ["mousePressed", "mouseReleased"].map(type => send("Input.dispatchMouseEvent", {
        type, ...point, button: "left", buttons: type === "mousePressed" ? 1 : 0, clickCount: 1,
      }));
      trigger = undefined;
    };
    await run('testEditor.start("' + kind + '","' + phase + '")');
    const row = await poll("testEditor.read()");
    assert.ok(row.target && row.down && row.click && row.handler && start, "Missing trusted click");
    await Promise.all(clicks);
    const after = await metrics();
    const layout = 1000 * (after.LayoutDuration - before.LayoutDuration);
    const style = 1000 * (after.RecalcStyleDuration - before.RecalcStyleDuration);
    const script = 1000 * (after.ScriptDuration - before.ScriptDuration);
    assert.ok([layout, style, script].every(Number.isFinite), "No Chromium renderer timings");
    assert.ok(Math.abs(row.input - start) < 50, "Host / browser input clocks diverged");
    if (row.saved) assert.ok(row.response && row.committed && row.textFrame, "Missing real response or projection");
    return { ...row, start, rtt: clock.rtt, layout, style, script };
  }
  return {
    open, stage, sample,
    resetCounts: () => run("testEditor.resetCounts()"),
    counts: () => run("testEditor.counts()"),
    async verifySelection(next) {
      await run("testEditor.hold()");
      await poll("testEditor.held()");
      await stage(next);
      await run('testEditor.start("selection", "held")');
      await poll("testEditor.confirmHeld()");
    },
    async verify(count) {
      assert.equal(await run('document.querySelectorAll(".ProseMirror [data-piece]").length'), count);
    },
    version: async () => (await send("Browser.getVersion")).product,
    async close() {
      sessionId = undefined;
      await send("Browser.close").catch(() => child.kill());
      await exited;
    },
  };
}

const rows = [], polls = [];
async function series(app, initial) {
  const checkSelection = values["check-selection"] && initial > 1000;
  const next = fixture(mkdtempSync(join(root, "case-")), cli, initial, samples, checkSelection);
  const first = next();
  const close = await app.open(first);
  if (values["measure-polls"]) {
    await app.resetCounts();
    await wait(10000);
    polls.push({ initial, phase: "mounted", ...await app.counts() });
  }
  for (const phase of ["idle", "decode"]) {
    await app.resetCounts();
    for (let i = 0; i < samples; i++) {
      for (const kind of i % 2 ? ["tasks", "sidebar"] : ["sidebar", "tasks"]) {
        const update = phase === "idle" ? null : next();
        if (update) await app.stage(update);
        const event = await app.sample(kind, phase);
        if (update?.meta.delta && initial > 1000) {
          assert.equal(event.nearTail, values.tail, "Wrong viewport");
          assert.equal(event.replacedHead, false, "Unrelated paragraph was replaced");
        }
        const row = { initial, delta: update?.meta.delta ?? false, count: update?.count ?? initial, native: update?.metrics, ...event };
        rows.push(row);
        if (i === 0 || (i + 1) % 5 === 0) {
          console.error(initial, phase, kind, JSON.stringify(summary(rows.filter(r =>
            r.initial === initial && r.phase === phase && r.kind === kind))));
        }
      }
    }
    polls.push({ initial, phase, ...await app.counts() });
  }
  await app.verify(initial + 2 * samples * 20);
  if (checkSelection) await app.verifySelection(next());
  await close();
}
let app;
try {
  if (values["check-diagnostics"]) process.env.VITE_PODCAST_SPEECH_PERF_PREVIEW = "1";
  await build({ logLevel: "error", plugins: [probes()], build: { outDir: dist, emptyOutDir: true } });
  app = await browser();
  const browserVersion = await app.version();
  if (values["check-diagnostics"]) {
    const diagnostic = fixture(mkdtempSync(join(root, "diagnostics-")), cli, 240, 1);
    const close = await app.open(diagnostic(), true);
    await close();
    console.error("Diagnostic menu, pre-open capture, hidden/expanded reads, copy, stop and clear passed.");
  }
  for (const initial of [240, 71920]) await series(app, initial);
  process.stdout.write(JSON.stringify({
    schema: 2, checkedSelection: values["check-selection"], viewport: values.tail ? "tail" : "head", browserVersion, arch: process.arch, cliFolder: /\/(debug|release)\/podcastctl$/.exec(cli)?.[1] ?? "other",
    unit: "ms", samples, columns: ["p50", "p95", "max"], groups: groups(rows), rows, polls,
  }) + "\n");
} finally {
  try { await app?.close(); }
  finally { rmSync(root, { recursive: true, force: true }); }
}
