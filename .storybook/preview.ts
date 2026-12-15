import { withThemeByClassName } from "@storybook/addon-themes";
import type { Preview } from "@storybook/react-vite";
import "../src/shared/theme/theme.css";

const preview: Preview = {
  parameters: { layout: "fullscreen" },
  decorators: [withThemeByClassName({ themes: { 浅色: "light", 深色: "dark" }, defaultTheme: "浅色", parentSelector: "html" })],
};
export default preview;
