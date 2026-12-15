import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, test } from "vitest";
import { gitWorktreePaths } from "./frontend-layout.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const pkg = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
const shellLocale = execFileSync("/usr/bin/locale", ["-a"], { encoding: "utf8" });
const appleBash = process.platform === "darwin" && /^3\.2\./.test(
  execFileSync("/bin/bash", ["-c", "printf '%s' \"$BASH_VERSION\""], { encoding: "utf8" }),
);

const generatedDirectoryNames = new Set(["node_modules", "dist", "dist-ssr", "logs", "__pycache__"]);
const generatedDirectoryPaths = new Set(["src-tauri/target", "src-tauri/gen/schemas", "public/demo", "storybook-static", "outputs", "release"]);

function archiveShellPaths(sourceRoot, relative = "") {
  return readdirSync(join(sourceRoot, relative), { withFileTypes: true }).flatMap((entry) => {
    const path = relative ? relative + "/" + entry.name : entry.name;
    if (entry.isDirectory() && entry.name !== ".git" && !generatedDirectoryNames.has(entry.name) && !generatedDirectoryPaths.has(path)) {
      return archiveShellPaths(sourceRoot, path);
    }
    // Do not follow archive/extracted symlinks out of the source tree.
    return entry.isFile() && path.endsWith(".sh") ? [path] : [];
  });
}

function shellVariableIssues(sourceRoot) {
  const scripts = existsSync(join(sourceRoot, ".git"))
    ? gitWorktreePaths(sourceRoot, ["*.sh"])
    : archiveShellPaths(sourceRoot).sort();
  const errors = [];
  for (const path of scripts) {
    if (!lstatSync(join(sourceRoot, path), { throwIfNoEntry: false })?.isFile()) continue;
    readFileSync(join(sourceRoot, path), "utf8").split("\n").forEach((line, index) => {
      if (/\$[A-Za-z_][A-Za-z0-9_]*[^\x00-\x7f]/.test(line)) {
        errors.push(`${path}:${index + 1} 请用 \${变量} 隔开非 ASCII 字符`);
      }
    });
  }
  return errors;
}

async function fixture(run) {
  const path = mkdtempSync(join(tmpdir(), "hatecut-source-test-"));
  try {
    const dir = join(path, "source with spaces");
    const bin = join(path, "older PATH");
    const home = join(path, "home");
    const cargoBin = join(home, "Cargo home", "bin");
    const log = join(path, "events");
    for (const folder of [join(dir, "scripts"), bin, cargoBin]) mkdirSync(folder, { recursive: true });
    for (const file of [".node-version", "rust-toolchain.toml", "scripts/bootstrap.sh", "scripts/source-tools.sh", "scripts/with-source-tools.sh"]) {
      copyFileSync(join(root, file), join(dir, file));
    }
    writeFileSync(join(dir, "package.json"), JSON.stringify({ packageManager: pkg.packageManager, scripts: pkg.scripts }, null, 2));
    writeFileSync(join(dir, "pnpm-lock.yaml"), "test lock\n");
    const pin = readFileSync(join(dir, ".node-version"), "utf8").trim();
    const env = {
      PATH: bin + ":/usr/bin:/bin", HOME: home, TMPDIR: path, CARGO_HOME: join(home, "Cargo home"),
      HATECUT_TOOLS_CACHE: join(path, "cache"), HATECUT_TEST_LOG: log,
    };
    const stub = (where, name, body) => {
      const output = join(where, name);
      writeFileSync(output, "#!/bin/bash\n" + body + "\n");
      chmodSync(output, 0o755);
    };
    stub(bin, "uname", 'if [[ $1 == -s ]]; then echo Darwin; else echo x86_64; fi');
    stub(bin, "xcrun", 'echo synthetic-sdk');
    const pnpmPin = pkg.packageManager.slice(5);
    const nodeBody = `
      case "$1" in
        --version) echo v${pin};;
        -e) exit 0;;
        */pnpm.cjs) echo ${pnpmPin};;
        scripts/dev.mjs) printf 'dev:%s:%s\\n' "$(node --version)" "$(pnpm --version)" >>"$HATECUT_TEST_LOG";;
        *) printf 'node:[%s]\\n' "$@" >>"$HATECUT_TEST_LOG";;
      esac`;
    const pnpmBody = `
      if [[ $1 == --version ]]; then echo ${pnpmPin}; exit 0; fi
      printf 'pnpm:%s\\n' "$*" >>"$HATECUT_TEST_LOG"
      if [[ $1 == install ]]; then
        mkdir -p node_modules/.pnpm
        cp pnpm-lock.yaml node_modules/.pnpm/lock.yaml
      fi`;
    stub(bin, "node", nodeBody);
    stub(bin, "pnpm", pnpmBody);
    stub(cargoBin, "rustup", 'printf "rustup:%s\\n" "$*" >>"$HATECUT_TEST_LOG"');
    stub(cargoBin, "cargo", 'printf "cargo:%s\\n" "$*" >>"$HATECUT_TEST_LOG"; [[ "$1" != --version ]] || echo cargo-fixture');
    const call = (args, overrides = {}) => spawnSync("/bin/bash", args, { cwd: dir, env: { ...env, ...overrides }, encoding: "utf8" });
    const concurrent = args => new Promise(resolve => {
      const child = spawn("/bin/bash", args, { cwd: dir, env });
      let stderr = "";
      child.stdout.resume();
      child.stderr.on("data", content => { stderr += content; });
      child.on("close", status => resolve({ status, stderr }));
    });
    const fakeArchives = () => {
      stub(bin, "shasum", "cat >/dev/null");
      stub(bin, "curl", `
        printf 'download:%s\\n' "$*" >>"$HATECUT_TEST_LOG"
        while [[ $# -gt 0 ]]; do
          if [[ $1 == -o ]]; then printf fixture > "$2"; exit 0; fi
          shift
        done
        exit 97`);
      stub(bin, "tar", `
        case "$2" in
          */node.tar.gz)
            dir="$4/node-v${pin}-darwin-x64/bin"
            mkdir -p "$dir"
            cat > "$dir/node" <<'NODE'
#!/bin/bash
${nodeBody}
NODE
            chmod +x "$dir/node";;
          */pnpm.tgz)
            mkdir -p "$4/package/bin"
            cat > "$4/package/bin/pnpm.cjs" <<'PNPM'
#!/bin/bash
${pnpmBody}
PNPM
            chmod +x "$4/package/bin/pnpm.cjs";;
          *) exit 97;;
        esac`);
    };
    await run({ path, dir, bin, cargoBin, log, pin, pnpmPin, env, stub, call, concurrent, fakeArchives });
  } finally {
    rmSync(path, { recursive: true, force: true });
  }
}

describe("源码命令工具链", () => {
  test("旧终端不含 Cargo 时解析 CARGO_HOME，保留 clean 的目录和 dry-run 参数", () => fixture(({ call, log }) => {
    const cmd = pkg.scripts["clean:rust"];
    expect(cmd).toMatch(/^bash scripts\/with-source-tools.sh rust cargo clean /);
    const result = call(["-c", cmd + " --dry-run"]);
    expect(result.status).toBe(0);
    const events = readFileSync(log, "utf8");
    expect(events).toMatch(/cargo:clean --manifest-path src-tauri\/Cargo.toml --target-dir src-tauri\/target --dry-run\n$/);
    expect(events).not.toContain("pnpm:");
  }));

  test("Node 23 的终端使用缓存里的固定 Node 24，转发带空格的参数", () => fixture(({ call, stub, dir, bin, pin, env, log }) => {
    stub(bin, "node", "echo v23.7.0");
    mkdirSync(join(dir, "node_modules", ".pnpm"), { recursive: true });
    copyFileSync(join(dir, "pnpm-lock.yaml"), join(dir, "node_modules", ".pnpm", "lock.yaml"));
    const managed = join(env.HATECUT_TOOLS_CACHE, "node-" + pin + "-darwin-x64", "bin");
    mkdirSync(managed, { recursive: true });
    stub(managed, "node", 'case "$1" in --version) echo v' + pin + ' ;; -e) exit 0 ;; *) printf "node:[%s]\\n" "$@" >>"$HATECUT_TEST_LOG" ;; esac');
    const result = call(["scripts/with-source-tools.sh", "node", "node", "some fixture", "one argument"]);
    expect(result.status).toBe(0);
    expect(readFileSync(log, "utf8")).toBe("node:[some fixture]\nnode:[one argument]\n");
  }));

  test("两条旧终端普通命令共用准备，仅下载一次，后续不联网且原版本不变", () => fixture(async ({ call, concurrent, stub, bin, fakeArchives, pin, pnpmPin, log }) => {
    stub(bin, "node", "echo v23.7.0");
    stub(bin, "pnpm", "echo 9.15.0");
    fakeArchives();
    const args = ["-c", pkg.scripts.dev];
    for (const result of await Promise.all([concurrent(args), concurrent(args)])) {
      expect(result.status, result.stderr).toBe(0);
    }
    stub(bin, "curl", "exit 97");
    expect(call(args).status).toBe(0);
    expect(call(["-c", "node --version; pnpm --version"]).stdout).toBe("v23.7.0\n9.15.0\n");
    const events = readFileSync(log, "utf8");
    expect(events.match(/^download:/gm)).toHaveLength(2);
    expect(events.match(/^pnpm:install --frozen-lockfile$/gm)).toHaveLength(1);
    expect(events.match(/^dev:.*$/gm)).toEqual(Array(3).fill(`dev:v${pin}:${pnpmPin}`));
  }));

  const locales = appleBash ? ["C", "en_US.UTF-8", "zh_CN.UTF-8"] : ["C"];
  test.each(locales)("Node 23 的冷启动在 %s 下准备后使用固定版本", locale => {
    expect(shellLocale.split(/\r?\n/)).toContain(locale);
    return fixture(({ call, stub, bin, fakeArchives, pin, pnpmPin, log }) => {
      const terminal = { LANG: locale, LC_ALL: locale };
      stub(bin, "node", "echo v23.7.0");
      stub(bin, "pnpm", "echo 9.15.0");
      fakeArchives();
      const cold = call(["-c", pkg.scripts.dev], terminal);
      expect(cold.status, cold.stderr).toBe(0);
      expect(cold.stdout).toContain(`准备官方 Node.js ${pin}（x64）…`);
      expect(cold.stdout).toContain(`准备 pnpm ${pnpmPin}…`);
      expect(readFileSync(log, "utf8")).toContain(`dev:v${pin}:${pnpmPin}\n`);
      stub(bin, "curl", "exit 97");
      expect(call(["-c", pkg.scripts.dev], terminal).status).toBe(0);
    });
  });

  test("普通 dev 从空工具缓存自动准备，校验失败时不启动", () => fixture(({ call, stub, bin, log }) => {
    stub(bin, "node", "echo v23.7.0");
    stub(bin, "curl", 'while [[ $# -gt 0 ]]; do if [[ $1 == -o ]]; then printf invalid > "$2"; exit 0; fi; shift; done; exit 97');
    const result = call(["-c", pkg.scripts.dev]);
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("校验失败");
    expect(existsSync(log)).toBe(false);
  }));

  test("首次启动先按锁安装，再走现有 dev 入口；准备模式不启动", () => fixture(({ call, log, stub, bin }) => {
    stub(bin, "curl", "exit 97"); // An exact installed toolchain must not fetch another.
    expect(call(["scripts/bootstrap.sh"]).status).toBe(0);
    let events = readFileSync(log, "utf8");
    expect(events.match(/^pnpm:.*$/gm)).toEqual(["pnpm:install --frozen-lockfile", "pnpm:run dev"]);
    expect(call(["scripts/bootstrap.sh", "--prepare"]).status).toBe(0);
    events = readFileSync(log, "utf8");
    expect(events.match(/pnpm:run dev/g)).toHaveLength(1);
    expect(events.match(/pnpm:install --frozen-lockfile/g)).toHaveLength(1);
    expect(call(["scripts/bootstrap.sh", "--", "run", "build", "--outDir", "fixture path"]).status).toBe(0);
    expect(readFileSync(log, "utf8")).toMatch(/pnpm:run build --outDir fixture path\n$/);
  }));

  test("只有依赖清单变化才再次安装，始终使用锁文件", () => fixture(({ call, dir, log }) => {
    const args = ["-c", pkg.scripts.dev];
    expect(call(args).status).toBe(0);
    writeFileSync(join(dir, "pnpm-lock.yaml"), "updated test lock\n");
    expect(call(args).status).toBe(0);
    expect(call(args).status).toBe(0);
    const events = readFileSync(log, "utf8");
    expect(events.match(/^pnpm:install --frozen-lockfile$/gm)).toHaveLength(2);
    expect(events.match(/^dev:/gm)).toHaveLength(3);
  }));

  test("Rust 组件缺失时只准备项目缓存，不改调用方的 Rust", () => fixture(({ call, stub, bin, cargoBin, env, log }) => {
    stub(cargoBin, "rustup", 'printf "user-rustup:%s\\n" "$*" >>"$HATECUT_TEST_LOG"; exit 1');
    stub(bin, "shasum", "cat >/dev/null");
    stub(bin, "curl", `
      while [[ "$1" != -o ]]; do shift; done
      cat > "$2" <<'RUSTUP'
#!/bin/bash
mkdir -p "$CARGO_HOME/bin"
cat > "$CARGO_HOME/bin/rustup" <<'MANAGED'
#!/bin/bash
if [[ $1 == run ]]; then [[ -e "$CARGO_HOME/ready" ]]; exit; fi
printf 'rustup:%s:%s\\n' "$RUSTUP_DIST_SERVER" "$*" >>"$HATECUT_TEST_LOG"
touch "$CARGO_HOME/ready"
MANAGED
printf '#!/bin/bash\\necho cargo-fixture\\n' > "$CARGO_HOME/bin/cargo"
chmod +x "$CARGO_HOME/bin/"*
RUSTUP
    `);
    const pin = readFileSync(join(root, "rust-toolchain.toml"), "utf8").match(/channel = "([^"]+)"/)[1];
    const result = call(["scripts/bootstrap.sh", "--check-tools"], appleBash ? { LC_ALL: "zh_CN.UTF-8" } : { LC_ALL: "C" });
    expect(result.status, result.stderr).toBe(0);
    expect(result.stdout).toContain(`准备 Rust ${pin}…`);
    const events = readFileSync(log, "utf8");
    expect(events).toContain("rustup:https://static.rust-lang.org:toolchain install " + pin + " --profile minimal --no-self-update --component rustfmt --component clippy");
    expect(events.match(/^user-rustup:.*$/gm).every(line => line.startsWith("user-rustup:run "))).toBe(true);
    expect(existsSync(join(env.CARGO_HOME, "ready"))).toBe(false);
    expect(events).not.toContain("pnpm:");
  }));

  test("失败或递归的依赖安装不会启动，下一次可以重新准备", () => fixture(({ call, stub, bin, log, pnpmPin }) => {
    stub(bin, "pnpm", `if [[ $1 == --version ]]; then echo ${pnpmPin}; else ${pkg.scripts.dev}; fi`);
    const args = ["-c", pkg.scripts.dev];
    const recursive = call(args);
    expect(recursive.status).not.toBe(0);
    expect(recursive.stderr).toContain("不能再次调用项目启动命令");
    expect(readFileSync(log, "utf8")).not.toMatch(/^dev:/m);
    stub(bin, "pnpm", `
      if [[ $1 == --version ]]; then echo ${pnpmPin}; exit; fi
      if [[ $1 == install && $2 == --frozen-lockfile ]]; then
        mkdir -p node_modules/.pnpm
        cp pnpm-lock.yaml node_modules/.pnpm/lock.yaml
      fi`);
    expect(call(args).status).toBe(0);
    expect(readFileSync(log, "utf8")).toMatch(/^dev:/m);
  }));

  test("不接受损坏的官方工具下载；失败时不安装依赖或启动", () => fixture(({ call, stub, bin, env, pin, log }) => {
    stub(bin, "node", "echo v23.7.0");
    stub(bin, "curl", 'while [[ $# -gt 0 ]]; do if [[ $1 == -o ]]; then printf stale > "$2"; exit 0; fi; shift; done; exit 97');
    const result = call(["scripts/bootstrap.sh", "--prepare"]);
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("校验失败");
    expect(existsSync(join(env.HATECUT_TOOLS_CACHE, "node-" + pin + "-darwin-x64"))).toBe(false);
    expect(existsSync(log)).toBe(false);
  }));

  test("工具校验不依赖外层终端的 locale", () => fixture(({ call, stub, bin, dir }) => {
    stub(bin, "curl", 'while [[ $1 != -o ]]; do shift; done; printf fixture > "$2"');
    const testLocale = { LANG: "C.UTF-8", LC_ALL: "C.UTF-8", LC_CTYPE: "C.UTF-8" };
    const result = call(["-eu", "-c", 'source scripts/source-tools.sh; source_download https://example.invalid/tool f16d05ec6b29248d2c61adb1e9263f78e4f7bace1b955014a2d17872cfe4064d "tool fixture"'], testLocale);
    expect(result.status, result.stderr).toBe(0);
    expect(readFileSync(join(dir, "tool fixture"), "utf8")).toBe("fixture");
  }));

  test("没有 macOS 工具时明确停止，不进入安装或启动", () => fixture(({ call, stub, bin, log }) => {
    stub(bin, "xcrun", "exit 1");
    const result = call(["scripts/bootstrap.sh"]);
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("xcode-select --install");
    expect(existsSync(log)).toBe(false);
  }));

  test("定位缺少的下载工具，而不是在中文提示处中止", () => fixture(({ call, stub, bin }) => {
    stub(bin, "node", "echo v23.7.0");
    const locale = appleBash ? "zh_CN.UTF-8" : "C";
    const result = call(["-c", 'command() { if [[ "$*" == "-v curl" ]]; then return 1; fi; builtin command "$@"; }; export -f command; ' + pkg.scripts.dev], { LC_ALL: locale });
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("缺少源码工具准备所需的 curl。");
  }));

  test("shell 变量紧接非 ASCII 字符时用花括号，兼容 macOS Bash 3.2", () => {
    expect(shellVariableIssues(root)).toEqual([]);
  });

  test("无 Git 的源码归档仍检查各目录的 shell，不读生成目录或符号链接", () => fixture(({ path, dir }) => {
    const incorrect = '#!/bin/bash\necho "$version…"\n';
    for (const area of [".github/actions/nested", "src/examples/deep", "scripts/target", "src-tauri/target", "src-tauri/gen/schemas",
      "node_modules/example", "public/demo", "release", "outputs", "dist", "storybook-static"]) {
      mkdirSync(join(dir, area), { recursive: true });
      writeFileSync(join(dir, area, "example.sh"), incorrect);
    }
    writeFileSync(join(dir, "root script.sh"), incorrect);
    writeFileSync(join(dir, "scripts", "quoted.sh"), 'echo "${version}…"\n');
    writeFileSync(join(path, "outside.sh"), incorrect);
    symlinkSync(join(path, "outside.sh"), join(dir, "linked.sh"));
    symlinkSync(path, join(dir, "linked-dir"));
    expect(shellVariableIssues(dir)).toEqual([
      ".github/actions/nested/example.sh:2 请用 ${变量} 隔开非 ASCII 字符",
      "root script.sh:2 请用 ${变量} 隔开非 ASCII 字符",
      "scripts/target/example.sh:2 请用 ${变量} 隔开非 ASCII 字符",
      "src/examples/deep/example.sh:2 请用 ${变量} 隔开非 ASCII 字符",
    ]);
  }));

  test("所有 pnpm 项目入口通过与用途匹配的工具链", () => {
    const scopes = {
      node: ["product:name", "product:icon", "dev:web", "build", "preview", "test", "storybook",
        "build-storybook", "lint:styles", "release:preview", "release:upload"],
      desktop: ["dev", "live:demo", "tauri", "release:mac", "bundle:mac", "release:publish"],
      rust: ["clean:rust"],
    };
    const known = Object.values(scopes).flat();
    expect(Object.keys(pkg.scripts).sort(), "新增命令需声明其工具链范围").toEqual(known.sort());
    for (const [scope, commands] of Object.entries(scopes)) {
      for (const key of commands) {
        expect(pkg.scripts[key], key).toMatch(new RegExp("^bash scripts/with-source-tools.sh " + scope + " +.+"));
      }
    }
  });
});
