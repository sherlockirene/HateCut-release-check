import { version as appVersion } from "../../../package.json";
import { test, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { UpdateContent } from "./UpdateDialog";
import * as Alert from "@radix-ui/react-alert-dialog";

test("更新显示版本、日志和确认操作，下载时不允许提前重启", () => {
  const info = { version: "1.2.0", current: "1.1.0", available: true, changes: ["改善试听"], bytes: 12582912, automatic: true };
  const render = (stage: "available" | "downloading" | "ready" | "failed") => renderToStaticMarkup(
    <Alert.Root open><Alert.Content forceMount><UpdateContent {...{ info, stage, progress: 42 }} onAction={() => {}} /></Alert.Content></Alert.Root>);
  expect(render("available")).toContain("改善试听");
  expect(render("available")).toContain("下载更新");
  expect(render("downloading")).toContain("42%");
  expect(render("downloading")).not.toContain("安装并重新启动");
  expect(render("ready")).toContain("安装并重新启动");
  expect(render("failed")).not.toContain("手动下载");
});

test("检查失败仍显示当前版本且无手动入口", () => {
  const html = renderToStaticMarkup(<Alert.Root open><Alert.Content forceMount>
    <UpdateContent stage="failed" progress={0} onAction={() => {}} />
  </Alert.Content></Alert.Root>);
  expect(html).toContain("当前版本 " + appVersion);
  expect(html).not.toMatch(/GitHub 发布页|导入更新/);
});

test("无渠道时不把当前版本误报成已是最新，也不提示重试", () => {
  const html = renderToStaticMarkup(<Alert.Root open><Alert.Content forceMount>
    <UpdateContent stage="disabled" progress={0} onAction={() => {}} />
  </Alert.Content></Alert.Root>);
  expect(html).toContain("未配置更新渠道");
  expect(html).toContain("当前版本 " + appVersion);
  expect(html).not.toMatch(/已是最新|下载更新|重试/);
});
