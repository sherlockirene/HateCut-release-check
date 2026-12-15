import { execFileSync } from "node:child_process";
import { lstatSync, mkdtempSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// app-icon.png is the unmodified, full-bleed artwork, not a previous resize.
const master = "app-icon.png";
const input = resolve(process.argv[2] || master);
const cli = fileURLToPath(new URL("../node_modules/@tauri-apps/cli/tauri.js", import.meta.url));
const png = Buffer.from("89504e470d0a1a0a0000000d49484452", "hex");
const sizes = { "32x32.png": 32, "128x128.png": 128, "128x128@2x.png": 256, "icon.png": 512 };
const icons = ["icon.icns", "icon.ico", ...Object.keys(sizes)];

function side(bytes) {
  if (bytes.length < 33 || !bytes.subarray(0, 16).equals(png)) return 0;
  const width = bytes.readUInt32BE(16);
  return width === bytes.readUInt32BE(20) ? width : 0;
}

// Tauri emits the ICNS entries in hash-map order. Canonicalize only their order,
// keeping the small legacy RGB/mask pairs together and the encoded pixels intact.
function stableMacIcon(data) {
  const order = ["is32", "s8mk", "il32", "l8mk", "ic07", "ic08", "ic09", "ic10", "ic11", "ic12", "ic13", "ic14"];
  const chunks = new Map();
  for (let at = 8; at < data.length;) {
    const tag = data.toString("ascii", at, at + 4);
    const size = data.readUInt32BE(at + 4);
    if (size < 8 || at + size > data.length || !order.includes(tag) || chunks.has(tag)) {
      throw Error("意外的 ICNS 图层：" + tag);
    }
    chunks.set(tag, data.subarray(at, at + size));
    at += size;
  }
  if (chunks.size !== order.length) throw Error("ICNS 图层不完整");
  return Buffer.concat([data.subarray(0, 8), ...order.map(tag => chunks.get(tag))]);
}

function replace(stage, files) {
  // Validate every target before writing. Same-volume rename makes each change
  // atomic; keep the previous bytes until all related assets are in place.
  const changes = [];
  for (const [path, data] of files) {
    const stat = lstatSync(path, { throwIfNoEntry: false });
    if (stat && !stat.isFile()) throw Error("拒绝覆盖非常规文件：" + path);
    const before = stat && readFileSync(path);
    if (before?.equals(data)) continue;
    const temporary = join(stage, "asset-" + changes.length);
    writeFileSync(temporary, data);
    changes.push({ path, temporary, before });
  }
  const written = [];
  try {
    for (const change of changes) {
      renameSync(change.temporary, change.path);
      written.push(change);
    }
  } catch (error) {
    for (const { path, temporary, before } of written.reverse()) {
      if (!before) rmSync(path);
      else {
        writeFileSync(temporary, before);
        renameSync(temporary, path);
      }
    }
    throw error;
  }
  console.log(changes.length ? "已更新：" + changes.map(c => c.path).join("、") : "图标已是最新，无需写入。");
}

function generate() {
  if (process.argv.length > 3) throw Error("用法：pnpm product:icon [方形 PNG 路径]");
  for (const dir of ["src-tauri", "src-tauri/icons"]) {
    if (!lstatSync(dir).isDirectory()) throw Error("图标目录无效：" + dir);
  }
  const stat = statSync(input);
  if (!stat.isFile() || stat.size > 20 * 1024 * 1024) throw Error("请选择不超过 20 MiB 的 PNG 文件。");
  const original = readFileSync(input);
  const width = side(original);
  if (width < 512 || width > 4096) throw Error("请提供边长 512–4096 像素的正方形 PNG 原图。");
  const stage = mkdtempSync(resolve(".product-icon-"));
  const render = (source, ...flags) => execFileSync(process.execPath,
    [cli, "icon", join(stage, source), "--output", stage, ...flags], { stdio: "pipe" });
  try {
    // Decode using the pinned Tauri CLI first. A truncated PNG embedded directly
    // in SVG could otherwise silently render as a fully transparent icon.
    writeFileSync(join(stage, "original.png"), original);
    render("original.png", "--png", "824");
    const tile = readFileSync(join(stage, "824x824.png")).toString("base64");
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="1024" height="1024">
      <defs><clipPath id="tile"><rect x="100" y="100" width="824" height="824" rx="185"/></clipPath></defs>
      <image x="100" y="100" width="824" height="824" clip-path="url(#tile)" xlink:href="data:image/png;base64,${tile}"/>
    </svg>`;
    writeFileSync(join(stage, "tile.svg"), svg);
    render("tile.svg");
    const files = [[master, original]];
    for (const name of icons) {
      const bytes = readFileSync(join(stage, name));
      const ok = name === "icon.icns" ? bytes.toString("ascii", 0, 4) === "icns" && bytes.readUInt32BE(4) === bytes.length
        : name === "icon.ico" ? bytes.readUInt32LE(0) === 65536 && bytes.readUInt16LE(4) > 0
        : side(bytes) === sizes[name] && bytes[25] === 6;
      if (!ok) throw Error("生成的图标不合规：" + name);
      files.push([join("src-tauri", "icons", name), name === "icon.icns" ? stableMacIcon(bytes) : bytes]);
    }
    replace(stage, files);
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
}

try {
  generate();
} catch (error) {
  console.error("未能替换图标：", error.message);
  process.exitCode = 1;
}
