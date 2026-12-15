import { execFileSync } from "node:child_process";
import assert from "node:assert/strict";
import { join, resolve } from "node:path";

const [directory, audio] = process.argv.slice(2).map(p => resolve(p));
const text = process.argv[4] || "大家好欢迎收听今天的播客我们来聊一聊怎样剪辑一段录音";
for (const op of ["transcribe", "align", "vad", "punctuate"]) {
  const input = JSON.stringify({ op, audio, text, units: [...text], ownedStartMs: 0, ownedEndMs: 7000 });
  const result = execFileSync("/usr/bin/sandbox-exec", [
    "-p", "(version 1)(allow default)(deny network*)(deny process-fork)",
    join(directory, "podcast-speech"), op, directory,
  ], { input: (input + "\n").repeat(2), cwd: directory, timeout: 30000,
    env: { HOME: directory, PATH: "/nonexistent" }, encoding: "utf8" });
  const [first, second] = result.trim().split("\n").map(line => JSON.parse(line));
  assert.deepEqual(first, second);
  if (op === "transcribe") assert.equal(first.items.map(i => i.text).join(""), text);
  if (op === "punctuate") assert.ok(process.argv[4] ? first.text.length > text.length : /大家好，欢迎/.test(first.text));
  if (op === "vad") assert.ok(first.spans.some(s => s.endMs > s.startMs));
  if (op === "align") {
    assert.equal(first.items.map(i => i.text).join(""), text);
    assert.ok(first.items.every(i => i.startMs >= 0 && i.endMs > i.startMs));
  }
  console.log(op, "通过");
}
