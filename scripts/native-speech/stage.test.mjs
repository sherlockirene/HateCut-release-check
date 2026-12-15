import { test, expect } from "vitest";
import { filesFor } from "./stage.mjs";

test("仅接受完整目录及签名清单内的单层文件名", () => {
  const entry = { name: "model.int8.onnx", size: 10, packed: 8 };
  const item = { id: "speech", available: { version: "1.0.1", bytes: 10, download: 8 } };
  const manifest = { version: "1.0.1", id: "speech", files: [entry] };
  expect(filesFor(item, manifest)).toEqual(["speech-model.int8.onnx.gz"]);
  expect(() => filesFor(item, { ...manifest, version: "1.0.2" })).toThrow();
  expect(() => filesFor({ ...item, available: undefined }, manifest)).toThrow();
  expect(() => filesFor(item, { ...manifest, files: [{ ...entry, name: "../key" }] })).toThrow();
});
