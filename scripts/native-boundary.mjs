import ts from "typescript";

const globals = new Set(["__TAURI__", "__TAURI_INTERNALS__", "__TAURI_IPC__"]);
const mockMethods = new Set(["mock", "doMock", "unmock", "doUnmock", "importActual", "importMock"]);

function unwrap(node) {
  while (node && (ts.isParenthesizedExpression(node) || ts.isAsExpression(node) ||
      ts.isNonNullExpression(node) || ts.isSatisfiesExpression(node) || ts.isTypeAssertionExpression(node))) {
    node = node.expression;
  }
  return node;
}

function literal(node) {
  node = unwrap(node);
  if (node && ts.isStringLiteralLike(node)) return node.text;
  if (node && ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.PlusToken) {
    const left = literal(node.left), right = literal(node.right);
    if (left !== undefined && right !== undefined) return left + right;
  }
}
const nativeModule = node => {
  const name = literal(node);
  return name?.startsWith("@tauri-apps/") ? name : undefined;
};

function callLabel(call) {
  const command = literal(call.arguments[0]) ?? "<动态>";
  // Several Tauri commands multiplex distinct operations in an argument.
  // A new literal operation on the same command is a new native edge.
  const fields = (node, names) => node && ts.isObjectLiteralExpression(node)
    ? node.properties.filter(p => (ts.isPropertyAssignment(p) || ts.isShorthandPropertyAssignment(p)) &&
      names.includes(p.name.text)) : [];
  const options = unwrap(call.arguments[1]);
  const kinds = fields(options, ["action", "op", "request"]).flatMap(field => {
    const value = ts.isPropertyAssignment(field) ? unwrap(field.initializer) : undefined;
    if (field.name.text !== "op" && value && ts.isObjectLiteralExpression(value)) {
      return fields(value, ["op"]).map(op => field.name.text + ".op=" + (literal(op.initializer) ?? "<动态>"));
    }
    return [field.name.text + "=" + (literal(value) ?? "<动态>")];
  });
  return [command, ...kinds.sort()].join(" ");
}

function scan(file, checker) {
  const uses = [], bindings = new Map();
  const add = (node, module, usage) => {
    uses.push({
      path: file.fileName, line: file.getLineAndCharacterOfPosition(node.getStart(file)).line + 1, module, usage,
    });
  };
  // Use the binding symbol, not the identifier's spelling: nested local
  // functions that happen to be named invoke are not a dependency on Tauri.
  for (const declaration of file.statements.filter(ts.isImportDeclaration)) {
    const module = nativeModule(declaration.moduleSpecifier);
    if (!module) continue;
    const clause = declaration.importClause;
    if (!clause) {
      add(declaration, module, "side-effect import");
      continue;
    }
    const bind = (name, symbol, typeOnly = clause.isTypeOnly) => {
      const local = name.text;
      const binding = checker.getSymbolAtLocation(name);
      if (binding) bindings.set(binding, { module, symbol, local });
      add(name, module, "import " + (typeOnly ? "type " : "") + symbol + (symbol === local ? "" : " as " + local));
    };
    if (clause.name) bind(clause.name, "default");
    const named = clause.namedBindings;
    if (named && ts.isNamespaceImport(named)) bind(named.name, "*");
    else for (const item of named?.elements ?? []) bind(item.name, item.propertyName?.text ?? item.name.text, clause.isTypeOnly || item.isTypeOnly);
  }
  function walk(node) {
    if (ts.isImportDeclaration(node)) return;
    if (ts.isExportDeclaration(node) && nativeModule(node.moduleSpecifier)) {
      add(node, nativeModule(node.moduleSpecifier), "re-export");
      return;
    }
    if (ts.isImportEqualsDeclaration(node) && ts.isExternalModuleReference(node.moduleReference)) {
      const module = nativeModule(node.moduleReference.expression);
      if (module) add(node, module, "import = require");
      return;
    }
    if (ts.isImportTypeNode(node) && ts.isLiteralTypeNode(node.argument)) {
      const module = nativeModule(node.argument.literal);
      if (module) add(node, module, "import() type");
    }
    if (ts.isCallExpression(node)) {
      const callee = unwrap(node.expression);
      const module = nativeModule(node.arguments[0]);
      if (module && callee.kind === ts.SyntaxKind.ImportKeyword) add(node, module, "dynamic import");
      if (module && ts.isIdentifier(callee) && callee.text === "require") add(node, module, "require");
      if (module && ts.isPropertyAccessExpression(callee) &&
          ts.isIdentifier(callee.expression) && callee.expression.text === "vi" && mockMethods.has(callee.name.text)) {
        add(node, module, "test " + callee.name.text);
      }
    }
    if (ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node)) {
      const name = ts.isPropertyAccessExpression(node) ? node.name.text : literal(node.argumentExpression);
      if (globals.has(name)) add(node, "Tauri global", name);
    }
    if (ts.isExportSpecifier(node) && !node.parent.parent.moduleSpecifier) {
      const binding = bindings.get(checker.getExportSpecifierLocalTargetSymbol(node));
      if (binding) add(node, binding.module, "reference " + binding.local);
      return;
    }
    if (ts.isIdentifier(node)) {
      const binding = bindings.get(checker.getSymbolAtLocation(node));
      if (binding) {
        let ref = node;
        while (ref.parent && unwrap(ref.parent) === node) ref = ref.parent;
        const { parent } = ref;
        const { module, symbol, local } = binding;
        if (ts.isCallExpression(parent) && parent.expression === ref) {
          const detail = module === "@tauri-apps/api/core" && symbol === "invoke" ? " " + callLabel(parent) :
            module === "@tauri-apps/api/event" ? " " + (literal(parent.arguments[0]) ?? "<动态>") : "";
          add(node, module, "call " + local + detail);
        } else if (ts.isNewExpression(parent) && parent.expression === ref) {
          add(node, module, "new " + local);
        } else {
          add(node, module, "reference " + local);
        }
      } else if (globals.has(node.text) && !ts.isPropertyAccessExpression(node.parent) &&
          !checker.getSymbolAtLocation(node)) {
        add(node, "Tauri global", node.text);
      }
    }
    ts.forEachChild(node, walk);
  }
  walk(file);
  return uses;
}

export function collectNativeUses(sources) {
  const files = Object.keys(sources).filter(path => path.startsWith("src/") && !path.startsWith("src/platform/"))
    .sort().map(path => "/" + path);
  const options = { noResolve: true, noLib: true, types: [], target: ts.ScriptTarget.Latest };
  const host = ts.createCompilerHost(options, true);
  host.getSourceFile = name => Object.hasOwn(sources, name.slice(1))
    ? ts.createSourceFile(name, sources[name.slice(1)], options.target, true) : undefined;
  const program = ts.createProgram(files, options, host);
  const checker = program.getTypeChecker();
  return files.flatMap(path => scan(program.getSourceFile(path), checker)).map(edge => ({ ...edge, path: edge.path.slice(1) }));
}

export function checkNativeBoundary(sources, legacy) {
  const key = (path, module, usage) => JSON.stringify([path, module, usage]);
  const pending = new Map();
  for (const [path, modules] of Object.entries(legacy)) {
    for (const [module, usages] of Object.entries(modules)) {
      for (const usage of usages) {
        const id = key(path, module, usage);
        pending.set(id, (pending.get(id) ?? 0) + 1);
      }
    }
  }
  const issues = [];
  for (const edge of collectNativeUses(sources)) {
    const id = key(edge.path, edge.module, edge.usage);
    const remaining = pending.get(id) ?? 0;
    if (remaining) {
      if (remaining === 1) pending.delete(id);
      else pending.set(id, remaining - 1);
    } else {
      issues.push({ ...edge, rule: "NATIVE_BOUNDARY",
        fix: "请在 src/platform/ 定义有业务名称的原生接口，页面或 Hook 调用接口。不要扩大历史清单。" });
    }
  }
  for (const [id, count] of pending) {
    const [path, module, usage] = JSON.parse(id);
    issues.push({ path, module, usage, count, rule: "STALE_NATIVE_EXCEPTION",
      fix: "此处已迁出或减少；请从 scripts/native-legacy.json 移除对应条目。" });
  }
  return issues;
}
