import { test, expect } from "vitest";
import { cpSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { execFileSync } from "node:child_process";

test("单次改名同步展示字段，保留工程和应用标识", () => {
  const dir = mkdtempSync(join(tmpdir(), "product-"));
  const read = name => readFileSync(join(dir, name), "utf8");
  try {
    for (const name of ["src-tauri/tauri.conf.json", "index.html", "README.md", "docs/cli.md"]) {
      cpSync(name, join(dir, name));
    }
    const before = JSON.parse(read("src-tauri/tauri.conf.json"));
    const run = name => execFileSync(process.execPath, [join(process.cwd(), "scripts/product-name.mjs"), name], { cwd: dir, stdio: "pipe" });
    run("样机 Studio");
    const config = JSON.parse(read("src-tauri/tauri.conf.json"));
    expect(config.productName).toBe("样机 Studio");
    expect(config.app.windows[0].title).toBe(config.productName);
    expect(config.bundle.fileAssociations[0].name).toBe("样机 Studio项目");
    expect(config.identifier).toBe("com.podcasteditor.desktop");
    before.productName = "样机 Studio";
    before.app.windows[0].title = before.productName;
    before.bundle.fileAssociations[0].name = "样机 Studio项目";
    expect(config).toEqual(before);
    expect(read("index.html")).toContain("<title>样机 Studio</title>");
    expect(read("README.md").split("\n", 1)[0]).toBe("# 样机 Studio");
    expect(read("docs/cli.md")).toContain('"/Applications/样机 Studio.app/Contents/MacOS/podcastctl"');
    run("Second");
    expect(read("README.md").split("\n", 1)[0]).toBe("# Second");
    expect(read("docs/cli.md")).toContain('"/Applications/Second.app/Contents/MacOS/podcastctl"');
    expect(() => run("../bad")).toThrow();
    expect(read("index.html")).toContain("<title>Second</title>");
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
