import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { gitWorktreePaths } from "./frontend-layout.mjs";
import { checkRepositoryLayout, checkSourceLength } from "./repository-layout.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const scopes = ["src-tauri/src/", "src-tauri/tests/", "src-tauri/benches/", "src-tauri/examples/", "src-tauri/build.rs", "scripts/", "docs/"];

test("保留 Cargo、CLI、外部工具入口和已记录历史规格的名字", () => {
  expect(checkRepositoryLayout([
    "src-tauri/build.rs", "src-tauri/src/lib.rs", "src-tauri/src/main.rs",
    "src-tauri/src/bin/podcastctl.rs", "src-tauri/src/audio/pcm_cache/cache_files.rs",
    "src-tauri/tests/media_cli/manuscript_edits.rs", "scripts/benchmark-editor-click.mjs",
    "scripts/editor-click/report.test.mjs", "scripts/prepare_workbench_audio.py", "scripts/speech-worker.py",
    "scripts/native-speech/test/first_install.py", "scripts/native-speech/asr-trace.h",
    "docs/cli.md", "docs/spec/2026-12-15-public-source-spec.md", "docs/spec/assets/example.png",
    "docs/spec/2026-12-06-项目基线-spec.md", "docs/spec/2026-12-11-podcast-skill-evals.md",
    "docs/spec/2026-12-14-editor-click-baseline.md", "docs/spec/2026-12-14-speech-pipeline-matrix.md",
    "docs/spec/2026-12-14-startup-record.md",
  ])).toEqual([]);
});

test.each([
  ["src-tauri/src/EditorState.rs", "RUST_MODULE_NAME", "editor_state.rs"],
  ["src-tauri/src/media/read-wave.rs", "RUST_MODULE_NAME", "snake_case"],
  ["src-tauri/src/SpeechData/tests.rs", "RUST_MODULE_NAME", "snake_case"],
  ["src-tauri/tests/media_cli/part2.rs", "RUST_ROLE_NAME", "职责"],
  ["scripts/editor_click/run.mjs", "SCRIPT_DIR_NAME", "editor-click"],
  ["scripts/native-speech/check_worker.mjs", "SCRIPT_NAME", "check-worker.mjs"],
  ["scripts/check-worker.mjs", "SCRIPT_OWNER", "scripts/native-speech/"],
  ["scripts/native-speech/old/check-worker.mjs", "SCRIPT_OWNER", "scripts/native-speech/"],
  ["scripts/native-speech/experimental/another-test.sh", "SCRIPT_GROUP_DEPTH", "scripts/native-speech/test/"],
  ["scripts/native-speech/Benchmark.py", "PYTHON_SCRIPT_NAME", "snake_case"],
  ["scripts/utils.mjs", "SCRIPT_ROLE_NAME", "职责"],
  ["docs/StartHere.md", "DOC_NAME", "start-here.md"],
  ["docs/spec/2026-12-15-草稿-spec.md", "SPEC_NAME", "YYYY-MM-DD"],
  ["docs/spec/2026-12-15-pipeline-design.md", "SPEC_NAME", "-spec.md"],
  ["docs/spec/archive/2026-12-15-project-layout-spec.md", "SPEC_PATH", "docs/spec/"],
  ["docs/spec/example.png", "SPEC_PATH", "docs/spec/assets/"],
  ["docs/spec/assets/2026-12-15-panel-spec.md", "SPEC_PATH", "docs/spec/"],
])("拒绝 %s 并提供 %s 改法", (path, rule, hint) => {
  const [issue] = checkRepositoryLayout([path]);
  expect(issue).toMatchObject({ path, rule });
  expect(issue.fix).toContain(hint);
});

test("历史兼容按单文件授权，不允许套用到新日期或挪进子目录", () => {
  const paths = [
    "docs/spec/2026-12-14-项目基线-spec.md",
    "docs/spec/archive/2026-12-14-startup-record.md",
  ];
  expect(checkRepositoryLayout(paths).map(({ rule }) => rule)).toEqual(["SPEC_NAME", "SPEC_PATH"]);
});

test.skipIf(!existsSync(join(root, ".git")))("工作树 Rust、脚本、文档路径符合可判定的规则", () => {
  const paths = gitWorktreePaths(root, scopes);
  expect(paths).toContain("src-tauri/src/project/store.rs");
  expect(paths).toContain("scripts/benchmark-editor-click.mjs");
  expect(paths).toContain("docs/architecture.md");
  const issues = checkRepositoryLayout(paths);
  expect(issues, issues.map(({ path, rule, fix }) => `${path} [${rule}] ${fix}`).join("\n")).toEqual([]);
});

const sourceScopes = ["src/", ...scopes.filter(path => path !== "docs/"), ".storybook/", "vite.config.ts", "stylelint.config.mjs"];

test("手写代码与测试最多 1000 行，忽略数据、文档与不属源码范围的目录", () => {
  const paths = [
    "src/features/editor/AtLimit.tsx", "src-tauri/tests/too_long.rs", "scripts/examples.mjs",
    "scripts/native-speech/inputs.lock.json", "docs/architecture.md", "node_modules/ignored.ts",
    "src-tauri/target/build/output.rs", "src/assets/example.svg",
  ];
  const inspected = [];
  const issues = checkSourceLength(paths, path => {
    inspected.push(path);
    if (path === paths[0]) return "code\r\n".repeat(1000);
    if (path === paths[1]) return "code\n".repeat(1000) + "last line";
    return "";
  });
  expect(inspected.toSorted()).toEqual(paths.slice(0, 3).toSorted());
  expect(issues).toEqual([{
    path: paths[1], rule: "SOURCE_LENGTH", lines: 1001,
    fix: expect.stringContaining("按职责拆分"),
  }]);
});

test.skipIf(!existsSync(join(root, ".git")))("工作树手写代码与测试均不超过 1000 行", () => {
  const realRoot = realpathSync(root);
  const issues = checkSourceLength(gitWorktreePaths(root, sourceScopes), path => {
    const file = join(realRoot, path);
    if (realpathSync(file) !== file) throw new Error(path + " 不应通过符号链接读取其他文件；请使用实际源码文件。");
    return readFileSync(file, "utf8");
  });
  expect(issues, issues.map(({ path, rule, lines, fix }) => `${path} [${rule}] ${lines} 行；${fix}`).join("\n")).toEqual([]);
});
