import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { gitFrontendPaths } from "./frontend-layout.mjs";
import { checkNativeBoundary } from "./native-boundary.mjs";

const repo = fileURLToPath(new URL("..", import.meta.url));
const legacyPath = "src/app/AppShell.tsx";
const core = "@tauri-apps/api/core";

test.each([
  ['import { invoke } from "@tauri-apps/api/core";', "import invoke"],
  ['import {\n  invoke as request\n} from "@tauri-apps/api/core";\nrequest("read");', "import invoke as request"],
  ['import * as native from "@tauri-apps/api/core"; native.invoke("read");', "import * as native"],
  ['import type { Channel } from "@tauri-apps/api/core";', "import type Channel"],
  ['import "@tauri-apps/api/core";', "side-effect import"],
  ['export { invoke as request } from "@tauri-apps/api/core";', "re-export"],
  ['import bridge = require("@tauri-apps/api/core");', "import = require"],
  ['const { invoke } = await import("@tauri-apps/api/core");', "dynamic import"],
  ['const native = await import(("@tauri-apps/" + "api/core"));', "dynamic import"],
  ['import { open } from "@tauri-apps/plugin-dialog";', "import open"],
  ['import { getCurrentWebview } from "@tauri-apps/api/webview";', "import getCurrentWebview"],
  ['import { mockIPC } from "@tauri-apps/api/mocks";', "import mockIPC"],
  ['const request = require("@tauri-apps/api/core").invoke;', "require"],
  ['const request = window["__TAURI_INTERNALS__"].invoke;', "__TAURI_INTERNALS__"],
  ['globalThis.__TAURI__?.core.invoke("read");', "__TAURI__"],
  ['vi.mock("@tauri-apps/api/core", () => ({}));', "test mock"],
])("拦截直接桥接：%s", (source, usage) => {
  const path = "src/features/example/Example.tsx";
  const findings = checkNativeBoundary({ [path]: source }, {});
  expect(findings).toEqual(expect.arrayContaining([
    expect.objectContaining({ path, rule: "NATIVE_BOUNDARY", usage, fix: expect.stringContaining("src/platform/") }),
  ]));
});

test("平台可导入原生模块；普通文案和非 Tauri 引用不误报", () => {
  expect(checkNativeBoundary({
    "src/platform/nativeExample.ts": 'import { invoke } from "@tauri-apps/api/core"; invoke("read");',
    "src/features/example/Example.tsx": [
      '// import { invoke } from "@tauri-apps/api/core";',
      'const tutorial = "window.__TAURI_INTERNALS__";',
      'const invoke = () => ""; invoke();',
    ].join("\n"),
  }, {})).toEqual([]);
});

const oldHeader = 'import { invoke } from "@tauri-apps/api/core";\n';
const oldCall = 'invoke("project_files");\n';
const oldAllowlist = { [legacyPath]: { [core]: ["import invoke", "call invoke project_files"] } };

test("现有文件仍不允许新增命令、重复直调、变相调用或扩大导入", () => {
  for (const [add, usage] of [
    ['invoke("new_command");', "call invoke new_command"],
    ['invoke("project_files");', "call invoke project_files"],
    ['invoke(command);', "call invoke <动态>"],
    ['const request = invoke; request("project_files");', "reference invoke"],
    ['(invoke as typeof invoke)("new_command");', "call invoke new_command"],
    ['const { invoke } = await import("@tauri-apps/api/core");', "dynamic import"],
  ['const native = await import(("@tauri-apps/" + "api/core"));', "dynamic import"],
  ['import { open } from "@tauri-apps/plugin-dialog";', "import open"],
  ['import { getCurrentWebview } from "@tauri-apps/api/webview";', "import getCurrentWebview"],
  ['import { mockIPC } from "@tauri-apps/api/mocks";', "import mockIPC"],
    ['import { Channel } from "@tauri-apps/api/core";', "import Channel"],
    ['export { invoke };', "reference invoke"],
  ]) {
    expect(checkNativeBoundary({ [legacyPath]: oldHeader + oldCall + add }, oldAllowlist))
      .toEqual(expect.arrayContaining([
        expect.objectContaining({ path: legacyPath, rule: "NATIVE_BOUNDARY", usage }),
      ]));
  }
});

test("即便 IPC 命令名相同，新增用途不能冒充已有 action", () => {
  const path = "src/features/speech/Runner.ts";
  const exceptions = { [path]: { [core]: ["import invoke", "call invoke speech_action action.op=status"] } };
  const source = oldHeader + 'invoke("speech_action", { action: { op: "new_operation" } });';
  expect(checkNativeBoundary({ [path]: source }, exceptions)).toMatchObject([
    { path, rule: "NATIVE_BOUNDARY", usage: "call invoke speech_action action.op=new_operation" },
    { path, rule: "STALE_NATIVE_EXCEPTION", usage: "call invoke speech_action action.op=status" },
  ]);
});

test("历史许可绑定路径和用量，迁出后必须删掉残留条目", () => {
  expect(checkNativeBoundary({ [legacyPath]: oldHeader + oldCall }, oldAllowlist)).toEqual([]);
  expect(checkNativeBoundary({ [legacyPath]: oldHeader }, oldAllowlist)).toMatchObject([
    { path: legacyPath, rule: "STALE_NATIVE_EXCEPTION", usage: "call invoke project_files" },
  ]);
  expect(checkNativeBoundary({ "src/features/example/Other.tsx": oldHeader + oldCall }, oldAllowlist)).toEqual(
    expect.arrayContaining([
      expect.objectContaining({ path: legacyPath, rule: "STALE_NATIVE_EXCEPTION" }),
      expect.objectContaining({ path: "src/features/example/Other.tsx", rule: "NATIVE_BOUNDARY", usage: "import invoke" }),
    ]));
});

test("普通的同名局部函数不继承 Tauri 导入的身份", () => {
  const text = oldHeader + oldCall + 'function fake(invoke: Function) { invoke("test"); }';
  expect(checkNativeBoundary({ [legacyPath]: text }, oldAllowlist)).toEqual([]);
});

test.skipIf(!existsSync(join(repo, ".git")))("工作树以前端原生边界接入 Tauri，不增加历史调用", () => {
  const legacy = JSON.parse(readFileSync(join(repo, "scripts/native-legacy.json"), "utf8"));
  const realSource = realpathSync(join(repo, "src"));
  const sources = Object.fromEntries(gitFrontendPaths(repo).filter(path => /\.[cm]?[jt]sx?$/.test(path) &&
    !path.startsWith("src/platform/")).map(path => {
    const file = join(repo, path);
    if (realpathSync(file) !== join(realSource, path.slice(4))) {
      throw new Error(path + " 不应通过符号链接读取其他文件；请使用实际源码文件。");
    }
    return [path, readFileSync(file, "utf8")];
  }));
  const findings = checkNativeBoundary(sources, legacy);
  const details = findings.map(({path, line, rule, module, usage, fix}) =>
    path + (line ? ":" + line : "") + " [" + rule + "] " + module + " " + usage + "。 " + fix).join("\n");
  expect(findings, "\n" + details + "\n详见 docs/architecture.md → 原生调用边界。").toEqual([]);
}, 30_000);

test.skipIf(!existsSync(join(repo, ".git")))("历史清单不允许业务生产直连特批；只保留环境探测和旧测试替身", () => {
  const legacy = JSON.parse(readFileSync(join(repo, "scripts/native-legacy.json"), "utf8"));
  const productionScoped = Object.fromEntries(Object.entries(legacy).filter(([path]) => !/\.(?:test|stories)\.[cm]?[jt]sx?$/.test(path)));
  expect(productionScoped, "业务生产原生调用请迁入 src/platform/，不应加入 scripts/native-legacy.json。").toEqual({
    "src/app/AppShell.tsx": { [core]: ["call isTauri", "import isTauri"] },
  });
});
