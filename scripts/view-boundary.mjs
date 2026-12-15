import { posix } from "node:path";
import ts from "typescript";

// These stateful flows cross the domain boundary through callbacks, not
// necessarily through a direct import of the native adapter.
const callbackFlows = new Map([
  ["/src/features/editor/useDraftCommands.tsx", "useDraftCommands"],
  ["/src/features/manuscript/annotations/useManuscriptAnnotation.tsx", "useManuscriptAnnotation"],
  ["/src/features/manuscript/selection/useManuscriptMove.tsx", "useManuscriptMove"],
  ["/src/features/manuscript/speech/useTranscriptionReview.tsx", "useTranscriptionReview"],
  ["/src/features/playback/useEditorPlayback.ts", "useEditorPlayback"],
]);
const isPlatform = path => path?.startsWith("/src/platform/");
const isNative = specifier => specifier?.startsWith("@tauri-apps/");
const isHook = name => /^use[A-Z]/.test(name);

function text(node) {
  if (node && ts.isStringLiteralLike(node)) return node.text;
  if (node && ts.isParenthesizedExpression(node)) return text(node.expression);
  if (node && ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.PlusToken) {
    const left = text(node.left), right = text(node.right);
    if (left !== undefined && right !== undefined) return left + right;
  }
}

// Undefined names means a whole-module edge. Explicit type-only dependencies
// are removed before interpreting either the module or its imported symbols.
function visitRuntimeImports(file, checker, use) {
  const edge = (at, names) => {
    const specifier = text(at);
    if (specifier !== undefined) use(at, specifier, names);
  };
  function visit(node) {
    if (ts.isImportDeclaration(node)) {
      const clause = node.importClause;
      if (clause?.isTypeOnly) return;
      if (!clause || clause.namedBindings && (ts.isNamespaceImport(clause.namedBindings) ||
          !clause.name && clause.namedBindings.elements.length === 0)) return edge(node.moduleSpecifier);
      const names = (clause.namedBindings?.elements ?? []).filter(item => !item.isTypeOnly)
        .map(item => (item.propertyName ?? item.name).text);
      if (clause.name) names.unshift("default");
      if (names.length) edge(node.moduleSpecifier, names);
      return;
    }
    if (ts.isExportDeclaration(node) && node.moduleSpecifier) {
      if (node.isTypeOnly) return;
      if (!node.exportClause || ts.isNamespaceExport(node.exportClause) || !node.exportClause.elements.length) return edge(node.moduleSpecifier);
      const names = node.exportClause.elements.filter(item => !item.isTypeOnly).map(item => (item.propertyName ?? item.name).text);
      if (names.length) edge(node.moduleSpecifier, names);
      return;
    }
    if (ts.isImportEqualsDeclaration(node) && !node.isTypeOnly && ts.isExternalModuleReference(node.moduleReference)) {
      return edge(node.moduleReference.expression);
    }
    if (ts.isCallExpression(node) && (node.expression.kind === ts.SyntaxKind.ImportKeyword ||
        ts.isIdentifier(node.expression) && node.expression.text === "require" && !checker.getSymbolAtLocation(node.expression))) {
      edge(node.arguments[0]);
    }
    ts.forEachChild(node, visit);
  }
  visit(file);
}

function memoryProject(sources, config) {
  const files = new Map(Object.entries(sources).map(([path, source]) => ["/" + path, source]));
  const dirs = new Set(["/"]);
  for (const file of files.keys()) {
    for (let dir = posix.dirname(file); !dirs.has(dir); dir = posix.dirname(dir)) dirs.add(dir);
  }
  const { options, errors } = ts.convertCompilerOptionsFromJson({
    module: "ESNext", moduleResolution: "bundler", ...config,
  }, "/");
  if (errors.length) throw new Error(ts.flattenDiagnosticMessageText(errors[0].messageText, "\n"));
  Object.assign(options, { noLib: true, types: [] });
  const host = ts.createCompilerHost(options, true);
  Object.assign(host, {
    getCurrentDirectory: () => "/",
    useCaseSensitiveFileNames: () => true,
    getCanonicalFileName: name => name,
    getSourceFile: (name, target) => files.has(name) ? ts.createSourceFile(name, files.get(name), target, true) : undefined,
    readFile: name => files.get(name),
    fileExists: name => files.has(name),
    directoryExists: name => dirs.has(name),
    getDirectories: () => [],
    realpath: name => name,
  });
  const program = ts.createProgram([...files.keys()], options, host);
  const cache = ts.createModuleResolutionCache("/", name => name, options);
  const resolve = (file, specifier) => ts.resolveModuleName(specifier, file.fileName, options, host, cache).resolvedModule?.resolvedFileName;
  return { program, resolve };
}

const typeOnly = decl => decl.isTypeOnly ||
  (ts.isImportSpecifier(decl) || ts.isExportSpecifier(decl)) && decl.parent.parent.isTypeOnly ||
  (ts.isNamespaceExport(decl) || ts.isNamespaceImport(decl)) && decl.parent.isTypeOnly;

export function checkViewBoundary(sources, config = {}) {
  const views = Object.keys(sources).filter(path => path.startsWith("src/") && path.endsWith("View.tsx")).sort();
  if (!views.length) return [];
  const { program, resolve } = memoryProject(sources, config);
  const checker = program.getTypeChecker();
  const directIO = new Map();
  function usesPlatform(file) {
    if (!directIO.has(file)) {
      let found = false;
      visitRuntimeImports(file, checker, (_, specifier) => { found ||= isNative(specifier) || isPlatform(resolve(file, specifier)); });
      directIO.set(file, found);
    }
    return directIO.get(file);
  }
  function original(symbol) {
    const visited = new Set();
    while (symbol && symbol.flags & ts.SymbolFlags.Alias) {
      if (visited.has(symbol) || symbol.declarations?.some(typeOnly)) return;
      visited.add(symbol);
      symbol = checker.getImmediateAliasedSymbol(symbol);
    }
    return symbol?.valueDeclaration;
  }

  const findings = new Map();
  for (const path of views) {
    const file = program.getSourceFile("/" + path);
    const add = (at, rule, target, symbol) => {
      const line = file.getLineAndCharacterOfPosition(at.getStart(file)).line + 1;
      const fix = "View 只负责展示；请把这段调用放到父级 Page、Dialog 或流程 Hook，再用 props 传入数据与回调。";
      findings.set(JSON.stringify([path, line, rule, target, symbol]), { path, line, rule, target, symbol, fix });
    };
    visitRuntimeImports(file, checker, (at, specifier, names) => {
      if (isNative(specifier)) return add(at, "VIEW_PLATFORM", specifier);
      const modulePath = resolve(file, specifier);
      if (isPlatform(modulePath)) return add(at, "VIEW_PLATFORM", modulePath.slice(1));
      const source = modulePath && program.getSourceFile(modulePath);
      const module = source && checker.getSymbolAtLocation(source);
      if (!module) return;
      for (const exported of checker.getExportsOfModule(module)) {
        if (names && !names.includes(exported.getName())) continue;
        const decl = original(exported);
        if (!decl) continue;
        const owner = decl.getSourceFile();
        if (isPlatform(owner.fileName)) add(at, "VIEW_PLATFORM", owner.fileName.slice(1));
        else if (decl.name && ts.isIdentifier(decl.name) && isHook(decl.name.text) &&
            (callbackFlows.get(owner.fileName) === decl.name.text || usesPlatform(owner))) {
          add(at, "VIEW_FLOW", owner.fileName.slice(1), decl.name.text);
        }
      }
    });
  }
  return [...findings.values()];
}

export function checkCoreDirection(sources, config = {}) {
  const modules = Object.keys(sources).filter(path =>
    /^src\/(?:platform|shared)\//.test(path) && !/\.(?:test|stories|d)\.[cm]?[jt]sx?$/.test(path)).sort();
  if (!modules.length) return [];
  const { program, resolve } = memoryProject(sources, config);
  const checker = program.getTypeChecker();
  const findings = [];
  for (const path of modules) {
    const file = program.getSourceFile("/" + path);
    visitRuntimeImports(file, checker, (at, specifier) => {
      const target = resolve(file, specifier);
      if (!target || !(/^\/src\/(?:app|features)\//.test(target) || target === "/src/main.tsx" ||
          path.startsWith("src/shared/") && isPlatform(target))) return;
      const line = file.getLineAndCharacterOfPosition(at.getStart(file)).line + 1;
      findings.push({ path, line, rule: "CORE_RUNTIME_DIRECTION", target: target.slice(1),
        fix: "shared/ 不运行平台或功能代码，platform/ 不反向加载页面。将通用逻辑放入 shared/；只描述契约时显式使用 import type。" });
    });
  }
  return findings;
}
