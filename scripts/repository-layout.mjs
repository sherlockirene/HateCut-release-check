const kebab = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/;
const snake = /^[a-z][a-z0-9]*(?:_[a-z0-9]+)*$/;
const generic = /^(?:utils?|helpers?|misc|part[0-9]+)$/;
const specName = /^[0-9]{4}-[0-9]{2}-[0-9]{2}-[a-z0-9]+(?:-[a-z0-9]+)*-spec\.md$/;

// Existing links: one original baseline, one evaluation report and three
// dated measurements. None of these names is an allowed pattern for new files.
const legacySpecs = new Set([
  "docs/spec/2026-12-06-项目基线-spec.md",
  "docs/spec/2026-12-11-podcast-skill-evals.md",
  "docs/spec/2026-12-14-editor-click-baseline.md",
  "docs/spec/2026-12-14-speech-pipeline-matrix.md",
  "docs/spec/2026-12-14-startup-record.md",
]);

// Unambiguous existing units. Generic names such as report.mjs and
// fixture.mjs already have context in their directory; do not claim them globally.
const scriptOwners = new Map([
  ["benchmark-editor-click.mjs", "scripts/"],
  ["asr-trace.h", "scripts/native-speech/"],
  ["build-arm-matrix.sh", "scripts/native-speech/"],
  ["check-worker.mjs", "scripts/native-speech/"],
  ["compile-worker.mjs", "scripts/native-speech/"],
  ["inputs.lock.json", "scripts/native-speech/"],
  ["private-workflows.test.mjs", "scripts/native-speech/"],
  ["runtime-only.mjs", "scripts/native-speech/"],
  ["runtime-only.test.mjs", "scripts/native-speech/"],
]);

function inspect(path) {
  const parts = path.split("/");
  const file = parts.at(-1);
  const issue = (rule, fix) => ({ path, rule, fix });
  if (/^src-tauri\/(?:src|tests|benches|examples)\//.test(path) && /\.rs$/i.test(file)) {
    const names = [...parts.slice(2, -1), file.slice(0, -3)];
    if (!file.endsWith(".rs") || names.some(name => !snake.test(name))) {
      return issue("RUST_MODULE_NAME", "Rust 手写模块及目录用小写 snake_case，例如 editor_state.rs。同步更新 mod、include! 和引用。");
    }
    if (names.some(name => generic.test(name))) {
      return issue("RUST_ROLE_NAME", "用实际职责命名 Rust 模块，例如 cache_files.rs，而不是 utils 或 part2。");
    }
    return;
  }
  if (parts[0] === "scripts") {
    const owner = scriptOwners.get(file);
    if (owner && path !== owner + file) return issue("SCRIPT_OWNER", `把 ${file} 放回 ${owner}，再更新调用方。`);
    if (!/\.(?:mjs|cjs|js|sh|py|h|mm)$/i.test(file)) return;
    const dirs = parts.slice(1, -1);
    if (dirs.some(dir => !kebab.test(dir))) return issue("SCRIPT_DIR_NAME", "脚本职责目录用小写加连字符，例如 editor-click。");
    if (dirs[0] === "editor-click" && dirs.length > 1) {
      return issue("SCRIPT_GROUP_DEPTH", "编辑器点击诊断与相关脚本就近放在 scripts/editor-click/。");
    }
    if (dirs[0] === "native-speech" && dirs.length > 1 &&
        !(dirs.length === 2 && dirs[1] === "test")) {
      return issue("SCRIPT_GROUP_DEPTH", "原生语音实现留在 scripts/native-speech/，独立夹具放 scripts/native-speech/test/。");
    }
    const dot = file.lastIndexOf(".");
    const suffix = file.slice(dot);
    const stem = file.slice(0, dot).replace(/\.test$/, "");
    if (generic.test(stem) || dirs.some(dir => generic.test(dir))) {
      return issue("SCRIPT_ROLE_NAME", "用验证或运行的实际职责给脚本命名，不使用 utils、misc 或 part2。");
    }
    if (suffix === ".py") {
      if (!(snake.test(file.slice(0, dot)) || kebab.test(file.slice(0, dot)))) {
        return issue("PYTHON_SCRIPT_NAME", "可导入的 Python 文件用 snake_case；已有命令风格可用小写加连字符，不能混写。");
      }
      return;
    }
    if (!/\.(?:mjs|cjs|js|sh|h|mm)$/.test(suffix) || !kebab.test(stem)) {
      return issue("SCRIPT_NAME", "脚本名用小写加连字符，例如 check-worker.mjs；Vitest 追加 .test.mjs。");
    }
    return;
  }
  if (parts[0] === "docs" && parts[1] === "spec") {
    if (legacySpecs.has(path)) return;
    if (parts[2] === "assets" && parts.length === 4 && !/\.md$/i.test(file)) return;
    if (parts.length !== 3 || !file.endsWith(".md")) {
      return issue("SPEC_PATH", "规格文档直接放在 docs/spec/，图片、表格等附件直接放在 docs/spec/assets/。");
    }
    if (!specName.test(file)) {
      return issue("SPEC_NAME", "新规格使用 YYYY-MM-DD-topic-spec.md，例如 2026-12-15-project-layout-spec.md。");
    }
    return;
  }
  if (parts[0] === "docs" && parts.length === 2 && /\.md$/i.test(file) &&
      (!file.endsWith(".md") || !kebab.test(file.slice(0, -3)))) {
    return issue("DOC_NAME", "常驻说明用小写加连字符，例如 start-here.md。日期规格放 docs/spec/。");
  }
}

export function checkRepositoryLayout(paths) {
  return [...new Set(paths)].sort().flatMap(path => {
    const error = inspect(path);
    return error ? [error] : [];
  });
}

const sourcePath = /^(?:src\/|src-tauri\/(?:src|tests|benches|examples)\/|scripts\/|\.storybook\/|src-tauri\/build\.rs$|(?:vite\.config\.ts|stylelint\.config\.mjs)$)/;
const codeSuffix = /\.(?:[cm]?[jt]sx?|css|rs|sh|py|[chm]|mm|cc|cpp|hpp)$/;
const maxSourceLines = 1000;

export function isHandwrittenSourcePath(path) {
  return sourcePath.test(path) && codeSuffix.test(path) && !path.endsWith(".generated.d.ts");
}

export function checkSourceLength(paths, readSource) {
  const issues = [];
  for (const path of [...new Set(paths)].sort().filter(isHandwrittenSourcePath)) {
    const source = readSource(path);
    const lines = source === "" ? 0 : source.split("\n").length - Number(source.endsWith("\n"));
    if (lines > maxSourceLines) issues.push({
      path, rule: "SOURCE_LENGTH", lines,
      fix: `最多 ${maxSourceLines} 行。按职责拆分，将独立规则、流程、视图或测试移至有实际含义的模块；不要绕过检查。`,
    });
  }
  return issues;
}
