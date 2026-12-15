import { existsSync } from "node:fs";
import type { StorybookConfig } from "@storybook/react-vite";

function localFixture(options?: { configType?: string; host?: string }) {
  if (options?.configType !== "DEVELOPMENT" || process.argv[2] !== "dev" || options.host !== "localhost") return;
  const dir = process.env.PODCAST_PREVIEW_DIR;
  return dir && existsSync(dir) ? dir : undefined;
}

const config: StorybookConfig = {
  framework: { name: "@storybook/react-vite", options: {} },
  addons: ["@storybook/addon-themes"],
  stories: ["../src/**/*.stories.tsx"],
  // Storybook 11 adds Vite's public/ to staticDirs even with copyPublicDir: false.
  staticDirs(dirs = [], options) {
    const assets = dirs.filter(dir => typeof dir !== "string" && dir.to === "/sb-common-assets");
    const fixture = localFixture(options);
    if (fixture) assets.push({ from: fixture, to: "/workbench-audio" });
    return assets;
  },
  viteFinal: (config, options) => ({
    ...config, publicDir: false,
    define: { ...config.define, __LOCAL_WORKBENCH_AUDIO__: Boolean(localFixture(options)) },
  }),
};
export default config;
