import { expect, test } from "vitest";
import { retentionLabel } from "./useRetainedPlayback";

test("仅原生端最终复核全部轨道覆盖后显示 100%，不能四舍五入冒进", () => {
  const p = { readyBytes: 1000, totalBytes: 1000, complete: false };
  expect(retentionLabel(p)).toBe("核对中");
  expect(retentionLabel({ ...p, readyBytes: 999 })).toBe("已缓存 99%");
  expect(retentionLabel({ ...p, readyBytes: 999, complete: true })).toBe("已缓存 99%");
  expect(retentionLabel({ ...p, complete: true })).toContain("100%");
});
