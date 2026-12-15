// Run only on a disposable copy. Never pass the source app to the cleanup command.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, sep } from "node:path";

const [source, catalog, previous] = process.argv.slice(2).map(path => realpathSync(path));
assert.equal(process.platform, "darwin");
assert.ok(source.endsWith(".app") && catalog);
const root = realpathSync(mkdtempSync(join(tmpdir(), "podcast-uninstall-")));
const app = join(root, "Test.app");
const home = join(root, "home");
const cli = join(app, "Contents/MacOS/podcastctl");
const data = join(home, "Library/Application Support/com.podcasteditor.desktop");
const original = join(home, "test.wav");
const legacy = join(data, "speech/model.part");
const env = { HOME: home, TMPDIR: home, PATH: "/usr/bin:/bin", LC_ALL: "en_US.UTF-8" };
function run(...args) {
  assert.equal(realpathSync(cli), cli);
  const result = JSON.parse(execFileSync(cli, args, { env, cwd: home, timeout: 180000 }));
  assert.equal(result.ok, true);
  return result.result;
}
function preview(op) {
  const plan = run("storage", op);
  assert.ok(plan.items.some(item => item.path === join(data, "speech")));
  assert.ok(plan.items.every(item => item.path.startsWith(home + sep) || item.path === app));
  assert.ok(plan.items.every(item => !item.name.startsWith("Codex")));
  if (op === "uninstall") assert.ok(plan.items.some(item => item.path === app));
  return plan.bytes;
}
try {
  mkdirSync(join(data, "speech"), { recursive: true });
  writeFileSync(original, "external");
  writeFileSync(legacy, "partial");
  if (previous) {
    assert.ok(previous.endsWith(".app"));
    execFileSync("/usr/bin/ditto", [previous, app]);
    run("components", "install", "--input", catalog, "--id", "speech");
    run("--project", join(home, "example.podedit"), "project", "create");
    rmSync(app, { recursive: true });
  }
  execFileSync("/usr/bin/ditto", [source, app]);
  if (previous) {
    assert.ok(run("components", "list").items.find(item => item.id === "speech")?.installed);
    run("--project", join(home, "example.podedit"), "project", "files");
    console.log("替换应用后工程和模型保留");
  }
  preview("uninstall");
  run("agent", "install");
  const skill = join(home, ".agents/skills/podcast-edit/SKILL.md");
  assert.ok(existsSync(skill));
  writeFileSync(skill, "edited");
  for (const id of ["speech", "punctuate", "media"]) {
    if (!previous || id !== "speech") run("components", "install", "--input", catalog, "--id", id);
  }
  const bytes = preview("models");
  assert.ok(bytes > 1e8);
  assert.equal(run("storage", "models", "--apply").bytes, bytes);
  assert.ok(!existsSync(legacy) && !existsSync(join(data, "components")));
  assert.ok(existsSync(skill));
  console.log("模型与组件清理通过", bytes);
  run("components", "install", "--input", catalog, "--id", "speech");
  mkdirSync(join(data, "speech"));
  writeFileSync(legacy, "legacy");
  const extra = [
    "Library/WebKit/com.podcasteditor.desktop",
    "Library/Caches/com.podcasteditor.desktop",
    "Library/WebKit/podcast-desktop",
    "Library/Caches/podcast-desktop/WebKit",
    "Library/Logs/com.podcasteditor.desktop",
    "Library/HTTPStorages/com.podcasteditor.desktop",
  ].map(path => join(home, path));
  for (const path of extra) {
    mkdirSync(path, { recursive: true });
    writeFileSync(join(path, "cache"), "cache");
  }
  const total = preview("uninstall");
  assert.equal(run("storage", "uninstall", "--apply").bytes, total);
  for (const path of [...extra, app, data]) {
    assert.ok(!existsSync(path), path);
  }
  assert.equal(readFileSync(original, "utf8"), "external");
  assert.equal(readFileSync(skill, "utf8"), "edited");
  if (previous) assert.ok(existsSync(join(home, "example.podedit")));
  execFileSync("/usr/bin/ditto", [source, app]);
  const retained = run("storage", "inspect").items;
  assert.ok(retained.every(item => item.name.startsWith("Codex")));
  assert.ok(retained.some(item => item.name === "Codex 集成"));
  assert.ok(retained.some(item => item.name === "Codex 技能"));
  assert.ok(run("components", "list").items.every(item => !item.installed));
  console.log("重新安装模型、卸载应用副本和保护自定义文件通过", total);
} finally {
  rmSync(root, { recursive: true, force: true });
}
