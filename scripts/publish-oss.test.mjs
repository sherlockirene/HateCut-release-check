import { test, expect } from "vitest";
import { distribute } from "./publish-oss.mjs";

const index = "podcast-desktop/releases/metadata-x64.json";
const plan = {
  index, metadata: { version: "1.0.0", arch: "x64" },
  files: ["a", "b"].map(name => ({ key: "podcast-desktop/releases/v1.0.0/x64/" + name, body: Buffer.from(name) })),
};
function mock() {
  const data = new Map();
  return {
    data, read: async key => data.get(key), download: async key => data.get(key),
    put: async (key, body) => data.set(key, body),
  };
}

test("下载损坏不更新索引，重试补齐缺失对象，重复发布不写入", async () => {
  const store = mock();
  await expect(distribute(plan, { ...store, download: async () => Buffer.from("bad") })).rejects.toThrow();
  expect(store.data.has(index)).toBe(false);
  await distribute(plan, store);
  expect([...store.data.keys()]).toEqual([...plan.files.map(f => f.key), index]);
  await distribute(plan, { ...store, put: () => { throw Error("重复写入"); } });
});

test("阻止同名覆盖、错误架构和降级", async () => {
  const store = mock();
  store.data.set(plan.files[0].key, Buffer.from("old"));
  await expect(distribute(plan, store)).rejects.toThrow(/冲突/);
  store.data.clear();
  for (const [version, arch] of [["2.0.0", "x64"], ["0.1.0", "arm64"]]) {
    store.data.set(index, Buffer.from(JSON.stringify({ version, arch })));
    await expect(distribute(plan, store)).rejects.toThrow();
    expect(store.data.size).toBe(1);
  }
});

test("发布构建不复制本机 public 试听目录", async () => {
  const { default: config } = await import("../vite.config.ts");
  expect(config.build?.copyPublicDir).toBe(false);
});

test("索引在上传期间发生变化时停止", async () => {
  const store = mock();
  await expect(distribute(plan, { ...store, download: async key => {
    store.data.set(index, Buffer.from("changed"));
    return store.data.get(key);
  } })).rejects.toThrow(/索引已变化/);
  expect(store.data.get(index).toString()).toBe("changed");
});

test("发布时仅接受与本架构和版本绑定的升级包", async () => {
  const { updateFiles } = await import("./update-package.mjs");
  const manifest = { version: "1.0.0", arch: "x64" };
  expect(() => updateFiles(manifest, Buffer.from("bad"), "bad")).toThrow(/签名/);
});
