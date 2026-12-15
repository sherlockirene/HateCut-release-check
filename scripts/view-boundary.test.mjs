import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { expect, test } from "vitest";
import { gitFrontendPaths } from "./frontend-layout.mjs";
import { checkCoreDirection, checkViewBoundary } from "./view-boundary.mjs";

const view = "src/features/projects/storage/ExampleView.tsx";
const storage = "src/features/projects/storage/";
const platform = "src/platform/nativeStorage.ts";
const fixture = {
  [platform]: "export function readStorage() {} export type StoragePlan = { bytes: number };",
  [storage + "useStorageDialog.ts"]: 'import { readStorage } from "../../../platform/nativeStorage";\nexport function useStorageDialog() { readStorage(); }\nexport function formatSpace() { return "1 GiB"; }',
  [storage + "useFocus.ts"]: 'import { useRef } from "react"; export function useFocus() { return useRef(null); }',
  [storage + "OtherCard.tsx"]: "export function OtherCard() { return null; }",
  "src/features/playback/useEditorPlayback.ts": "export function useEditorPlayback() {}",
};
const check = (source, extra, options) => checkViewBoundary({ ...fixture, ...extra, [view]: source }, options);

test.each([
  ['import { readStorage } from "../../../platform/nativeStorage";', "VIEW_PLATFORM"],
  ['import { readStorage as load } from "../../../platform/./nested/../nativeStorage.js";', "VIEW_PLATFORM"],
  ['import "../../../platform/nativeStorage";', "VIEW_PLATFORM"],
  ['export { readStorage as load } from "../../../platform/nativeStorage";', "VIEW_PLATFORM"],
  ['const native = require("../../../platform/nativeStorage");', "VIEW_PLATFORM"],
  ['const native = await import(("../" + "../../platform/nativeStorage"));', "VIEW_PLATFORM"],
  ['import native = require("../../../platform/nativeStorage");', "VIEW_PLATFORM"],
  ['import { invoke } from "@tauri-apps/api/core";', "VIEW_PLATFORM"],
  ['import { useStorageDialog as useFocus } from "./useStorageDialog";', "VIEW_FLOW"],
  ['import * as flow from "./useStorageDialog";', "VIEW_FLOW"],
  ['export * from "./useStorageDialog";', "VIEW_FLOW"],
  ['const flow = require("./useStorageDialog");', "VIEW_FLOW"],
  ['const flow = await import("./useStorageDialog");', "VIEW_FLOW"],
  ['import { useEditorPlayback } from "../../playback/useEditorPlayback";', "VIEW_FLOW"],
])("呈现文件阻止运行时依赖：%s", (code, rule) => {
  const diagnostics = check("// first line\n" + code);
  expect(diagnostics).toEqual([
    expect.objectContaining({ path: view, line: 2, rule, fix: expect.stringContaining("props") }),
  ]);
});

test("按实际 TypeScript 配置解析字面别名，不猜测未知别名", () => {
  const code = 'import { readStorage } from "@/platform/nativeStorage";';
  expect(check(code)).toEqual([]);
  expect(check(code, {}, { paths: { "@/*": ["./src/*"] } })).toMatchObject([
    { path: view, line: 1, rule: "VIEW_PLATFORM", target: platform },
  ]);
});

test("显式静态转发仍识别源模块及符号，别名不会改变边界", () => {
  const extra = {
    [storage + "exports.ts"]: 'export { readStorage as load } from "../../../platform/nativeStorage";\nexport { useStorageDialog as usePreview, formatSpace } from "./useStorageDialog";',
    [storage + "reexport.ts"]: 'import { load, usePreview } from "./exports"; export { load as get, usePreview as show };',
  };
  expect(check('import { get, show } from "./reexport";\nimport { formatSpace } from "./exports";', extra)).toMatchObject([
    { path: view, line: 1, rule: "VIEW_PLATFORM", target: platform },
    { path: view, line: 1, rule: "VIEW_FLOW", symbol: "useStorageDialog" },
  ]);
});

test("新增 Hook 的运行时原生依赖可客观识别，不用预先登记名字", () => {
  const extra = { [storage + "dialogSetup.ts"]: 'import { readStorage } from "../../../platform/nativeStorage"; export const useExtraPreview = () => readStorage();' };
  expect(check('import { useExtraPreview as preview } from "./dialogSetup";', extra))
    .toMatchObject([{ path: view, rule: "VIEW_FLOW", symbol: "useExtraPreview" }]);
});

test("可使用 React、本地 UI Hook、纯计算、其他视图和擦除的类型", () => {
  expect(check([
    'import { useState, useRef } from "react";',
    'import { useFocus } from "./useFocus";',
    'import { OtherCard } from "./OtherCard";',
    'import { formatSpace } from "./useStorageDialog";',
    'import type { StoragePlan } from "../../../platform/nativeStorage";',
    'import { type StoragePlan as Plan } from "../../../platform/nativeStorage";',
    'export type { StoragePlan } from "../../../platform/nativeStorage";',
    'import { type StoragePlan as Another, format } from "./typeExports";',
    'type Reader = typeof import("../../../platform/nativeStorage");',
    'const hint = "require(\'../../../platform/nativeStorage\')";',
    'function showInfo(require: (value: string) => string) { return require("../../../platform/nativeStorage"); }',
    '// import { readStorage } from "../../../platform/nativeStorage";',
  ].join("\n"), {
    [storage + "typeExports.ts"]: 'export type { StoragePlan } from "../../../platform/nativeStorage"; export function format() {}',
  })).toEqual([]);
});

test("静态转发里的纯类型不作为值，单纯命名为 useX 或返回 JSX 不算业务", () => {
  const extra = {
    [storage + "types.ts"]: 'export type { readStorage } from "../../../platform/nativeStorage";',
    [storage + "useTooltip.tsx"]: 'import type { StoragePlan } from "../../../platform/nativeStorage"; export function useTooltip() { return <span />; }',
  };
  expect(check('export * from "./types"; import { useTooltip } from "./useTooltip";', extra)).toEqual([]);
});

test("不强制 UI 一律用 View 命名、不拦页面与测试职责、不追推普通组件内部", () => {
  const hook = 'import { useStorageDialog } from "./useStorageDialog";';
  const extra = Object.fromEntries(["SetupPage.tsx", "SetupDialog.tsx", "SetupCard.tsx", "ExampleView.test.tsx", "ExampleView.stories.tsx"]
    .map(name => [storage + name, hook]));
  expect(check('import Setup from "./SetupPage";', extra)).toEqual([]);
});


const directionProject = {
  "src/platform/reader.ts": 'export function read() {}',
  "src/shared/contract.ts": 'export type Contract = string;',
  "src/app/AppShell.tsx": 'export function AppShell() { return null; }',
  "src/features/example/flow.ts": 'export function flow() {} export type Result = string;',
};

test.each([
  ["src/shared/bad.ts", 'import { flow } from "../features/example/flow";', "src/features/example/flow.ts"],
  ["src/shared/bad.ts", 'import {} from "../platform/reader";', "src/platform/reader.ts"],
  ["src/shared/bad.ts", 'export {} from "../platform/reader";', "src/platform/reader.ts"],
  ["src/platform/bad.ts", 'export * from "../app/AppShell";', "src/app/AppShell.tsx"],
  ["src/platform/bad.ts", 'const query = import(("../features" + "/example/flow"));', "src/features/example/flow.ts"],
  ["src/platform/bad.ts", 'const query = require("@/features/example/flow");', "src/features/example/flow.ts"],
])("运行时依赖不能向上：%s %s", (path, content, target) => {
  expect(checkCoreDirection({ ...directionProject, [path]: "// one\n" + content }, { paths: { "@/*": ["./src/*"] } }))
    .toMatchObject([{ path, line: 2, rule: "CORE_RUNTIME_DIRECTION", target, fix: expect.stringContaining("shared/") }]);
});

test("平台能引用共享代码和显式类型，测试入口可直接挂载真实功能", () => {
  expect(checkCoreDirection({
    ...directionProject,
    "src/platform/legitimate.ts": 'import type { Result } from "../features/example/flow"; import "../shared/contract";',
    "src/platform/legitimate.test.ts": 'import { flow } from "../features/example/flow";',
    "src/shared/legitimate.ts": 'export type { Result } from "../features/example/flow";',
  })).toEqual([]);
});

const repo = fileURLToPath(new URL("..", import.meta.url));
test.skipIf(!existsSync(join(repo, ".git")))("当前工作树的 View 不接原生或业务流程", () => {
  const config = ts.readConfigFile(join(repo, "tsconfig.json"), ts.sys.readFile);
  expect(config.error).toBeUndefined();
  const sourceRoot = realpathSync(join(repo, "src"));
  const sources = Object.fromEntries(gitFrontendPaths(repo).filter(path => /\.[cm]?[jt]sx?$/.test(path)).map(path => {
    const file = join(repo, path);
    if (realpathSync(file) !== join(sourceRoot, path.slice("src/".length))) {
      throw new Error(path + " 不应通过符号链接读取其他文件；请使用实际源码文件。");
    }
    return [path, readFileSync(file, "utf8")];
  }));
  const findings = [
    ...checkViewBoundary(sources, config.config.compilerOptions),
    ...checkCoreDirection(sources, config.config.compilerOptions),
  ];
  const details = findings.map(({ path, line, rule, target, symbol, fix }) =>
    path + ":" + line + " [" + rule + "] " + target + (symbol ? " → " + symbol : "") + "。 " + fix).join("\n");
  expect(findings, "\n" + details + "\n详见 docs/architecture.md → 前端文件与命名。").toEqual([]);
}, 30_000);
