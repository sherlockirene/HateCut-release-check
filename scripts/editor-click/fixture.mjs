// A real podcastctl Store and timeline_document_json. No user paths or sound.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { closeSync, ftruncateSync, openSync, writeFileSync, writeSync } from "node:fs";
import { join } from "node:path";

export function fixture(root, cli, initial, samples, checkSelection = false) {
  const media = join(root, "silence.wav");
  const input = join(root, "words.json");
  const project = join(root, "synthetic.podedit");
  const seconds = initial > 1000 ? 18000 : 300;
  const rate = 8000;
  const bytes = rate * 2 * seconds;
  const header = Buffer.from("RIFF....WAVEfmt ....................data....");
  header.writeUInt32LE(bytes + 36, 4);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.writeUInt32LE(bytes, 40);
  const f = openSync(media, "wx");
  try {
    writeSync(f, header);
    ftruncateSync(f, bytes + 44); // Sparse, never read into the editor.
  } finally { closeSync(f); }

  const invoke = (...args) => execFileSync(cli, ["--project", project, ...args], {
    stdio: ["ignore", "pipe", "pipe"], timeout: 30000, maxBuffer: 64 * 1024 ** 2,
    env: { PATH: process.env.PATH, HOME: root, TMPDIR: root, LC_ALL: "en_US.UTF-8" },
  });
  const run = (...args) => {
    const response = JSON.parse(invoke(...args));
    assert.equal(response.ok, true);
    return response.result;
  };
  run("project", "create");
  const asset = run("asset", "add", "--input", media);
  assert.equal(asset.media.durationUs, seconds * 1e6);
  const text = "小车经过路口后沿着绿道前进然后回到起点。";
  const words = Array.from({ length: initial + (2 * samples + Number(checkSelection)) * 20 }, (_, i) => ({
    id: "word-" + i, text: text[i % text.length], characterTimed: true,
    startUs: i * 240000, endUs: i * 240000 + 220000,
  }));
  assert.ok(words.at(-1).endUs < seconds * 1e6);
  let count = initial;
  let previous;
  return () => {
    writeFileSync(input, JSON.stringify({ words: words.slice(0, count) }));
    const before = performance.now();
    run("track", "put-document", "--asset", asset.id, "--stream", "0", "--input", input);
    const writeMs = performance.now() - before;
    if (!previous) {
      writeFileSync(input, JSON.stringify([{
        id: "recording", sourceId: asset.id, sourceStartFrame: 0, sourceEndFrame: seconds * 48000,
      }]));
      run("timeline", "compose", "--base-revision", String(run("project", "status").revision), "--input", input);
    }
    const started = performance.now();
    const feed = previous ? run("timeline", "changes", "--after", String(previous.change)) : undefined;
    const snapshot = performance.now();
    if (previous && !feed.reset) {
      assert.equal(feed.changes.length, 1);
      const patch = feed.changes[0];
      assert.equal(patch.speech.stream, 0);
      assert.equal(patch.baseChange, previous.change);
      assert.equal(patch.audioRevision, previous.audioRevision);
      assert.deepEqual(patch.remove, []);
      assert.equal(patch.words.length, 20);
      const data = Buffer.from(JSON.stringify(feed));
      const { revision, change, audioRevision } = patch;
      const endId = patch.words.at(-1).id;
      assert.equal(patch.words.at(-1).text, words[count - 1].text);
      if (count === words.length) {
        const latest = run("timeline", "document");
        assert.equal(latest.change, change);
        assert.equal(latest.words.length, count);
        assert.deepEqual(latest.words.slice(-20), patch.words);
      }
      const packet = { count, data, metrics: { writeMs, changesMs: snapshot - started, bytes: data.length },
        meta: { asset: { ...asset, path: "/Synthetic/silence.wav", alignedStreams: [0] },
          revision, change, after: previous.change, delta: true, count, endId, endText: patch.words.at(-1).text } };
      previous = { change, audioRevision, endId };
      count += 20;
      return packet;
    }
    const response = invoke("timeline", "document");
    const documentMs = performance.now() - snapshot;
    const prefix = '{"schemaVersion":1,"ok":true,"result":';
    assert.equal(response.subarray(0, prefix.length).toString(), prefix);
    const data = response.subarray(prefix.length, -2);
    const doc = JSON.parse(data);
    assert.equal(doc.words.length, count);
    assert.ok(doc.words.at(-1).characterTimed);
    assert.equal(doc.words.at(-1).text, words[count - 1].text);
    if (previous) {
      assert.ok(doc.change > previous.change);
      assert.equal(doc.audioRevision, previous.audioRevision);
      assert.equal(doc.words[count - 21].id, previous.endId);
    }
    const { revision, change, audioRevision } = doc;
    const endId = doc.words.at(-1).id;
    const packet = {
      count, data, metrics: { writeMs, changesMs: snapshot - started, documentMs, bytes: data.length },
      meta: { asset: { ...asset, path: "/Synthetic/silence.wav", alignedStreams: [0] },
        revision, change, after: previous?.change, feed, count, endId, endText: doc.words.at(-1).text },
    };
    previous = { change, audioRevision, endId };
    count += 20;
    return packet;
  };
}
