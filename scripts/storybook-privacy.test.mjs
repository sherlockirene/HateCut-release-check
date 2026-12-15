import { expect, test, vi } from "vitest";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

test("Vite 不扫描本机 public 试听目录", async () => {
  const { default: config } = await import("../vite.config.ts");
  expect(config.publicDir).toBe(false);
});

test("仅 localhost 的 storybook dev 可挂载试听夹具，静态构建不复制本机目录", async () => {
  const fixture = mkdtempSync(join(tmpdir(), "storybook-privacy-"));
  const argv = process.argv;
  try {
    writeFileSync(join(fixture, "source.srt"), "synthetic-only");
    vi.stubEnv("PODCAST_PREVIEW_DIR", fixture);
    vi.stubEnv("NODE_ENV", "development");
    const { default: config } = await import("../.storybook/main.ts");
    const common = { from: "/storybook/assets/browser", to: "/sb-common-assets" };
    const dirs = (command, configType, host = "localhost") => {
      process.argv = [argv[0], "storybook", command];
      if (Array.isArray(config.staticDirs)) return config.staticDirs;
      return config.staticDirs([common, { from: "/app/public", to: "/" }], { configType, host });
    };
    expect(dirs("build", "PRODUCTION")).toEqual([common]);
    expect(dirs("build", "DEVELOPMENT")).toEqual([common]);
    expect(dirs("dev", "PRODUCTION")).toEqual([common]);
    expect(dirs("index", "DEVELOPMENT")).toEqual([common]);
    expect(dirs("dev", "DEVELOPMENT", "0.0.0.0")).toEqual([common]);
    expect(dirs("dev", "DEVELOPMENT")).toEqual([common, { from: fixture, to: "/workbench-audio" }]);
    const preview = (configType, host = "localhost") => config.viteFinal({}, { configType, host });
    expect(preview("DEVELOPMENT").define.__LOCAL_WORKBENCH_AUDIO__).toBe(true);
    expect(preview("DEVELOPMENT", "0.0.0.0").define.__LOCAL_WORKBENCH_AUDIO__).toBe(false);
    expect(preview("PRODUCTION").define.__LOCAL_WORKBENCH_AUDIO__).toBe(false);
    expect(preview("PRODUCTION").publicDir).toBe(false);
    vi.stubEnv("PODCAST_PREVIEW_DIR", "");
    expect(preview("DEVELOPMENT").define.__LOCAL_WORKBENCH_AUDIO__).toBe(false);
  } finally {
    process.argv = argv;
    vi.unstubAllEnvs();
    rmSync(fixture, { recursive: true, force: true });
  }
});
