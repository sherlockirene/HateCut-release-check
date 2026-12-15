import { expect, test } from "vitest";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

test("图标命令拒绝错误或截断的 PNG，原图与现有图标不变", () => {
  const dir = mkdtempSync(join(tmpdir(), "product-icon-"));
  try {
    const script = resolve("scripts/product-icon.mjs");
    const icons = join(dir, "src-tauri/icons");
    mkdirSync(icons, { recursive: true });
    writeFileSync(join(dir, "app-icon.png"), "original");
    writeFileSync(join(icons, "icon.icns"), "old");
    const input = join(dir, "input file.png");
    const broken = readFileSync("app-icon.png").subarray(0, 40);
    const wide = Buffer.from(broken);
    wide.writeUInt32BE(1000, 16);
    for (const invalid of [Buffer.from("not png"), wide, broken]) {
      writeFileSync(input, invalid);
      expect(() => execFileSync(process.execPath, [script, input], { cwd: dir, stdio: "pipe" })).toThrow();
    }
    expect(readdirSync(icons)).toEqual(["icon.icns"]);
    expect(readFileSync(join(icons, "icon.icns"), "utf8")).toBe("old");
    expect(readFileSync(join(dir, "app-icon.png"), "utf8")).toBe("original");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("统一图标命令接入首页及 Tauri 桌面资源", () => {
  expect(JSON.parse(readFileSync("package.json")).scripts["product:icon"]).toBe("bash scripts/with-source-tools.sh node node scripts/product-icon.mjs");
  const icons = JSON.parse(readFileSync("src-tauri/tauri.conf.json")).bundle.icon;
  for (const icon of icons) expect(readFileSync(join("src-tauri", icon)).length).toBeGreaterThan(100);
  expect(readFileSync("src/features/projects/import/ImportPage.tsx", "utf8")).toContain("icons/128x128.png");
  expect(readFileSync("index.html", "utf8")).toContain("icons/32x32.png");
});

test("桌面图标尺寸齐全，ICNS 图层顺序稳定并保留小图遮罩", () => {
  const read = file => readFileSync(join("src-tauri/icons", file));
  for (const [file, size] of [["32x32.png", 32], ["128x128.png", 128], ["128x128@2x.png", 256], ["icon.png", 512]]) {
    const buffer = read(file);
    expect([buffer.readUInt32BE(16), buffer.readUInt32BE(20), buffer[25]]).toEqual([size, size, 6]);
  }
  const data = read("icon.icns");
  const entries = [];
  for (let i = 8; i < data.length;) {
    const size = data.readUInt32BE(i + 4);
    expect(size).toBeGreaterThan(8);
    expect(size).toBeLessThanOrEqual(data.length - i);
    entries.push(data.toString("ascii", i, i + 4));
    i += size;
  }
  expect(entries).toEqual(["is32", "s8mk", "il32", "l8mk", "ic07", "ic08", "ic09", "ic10", "ic11", "ic12", "ic13", "ic14"]);
});
