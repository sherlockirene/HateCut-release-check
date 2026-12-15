import { expect, test } from "vitest";
import { formatCacheBytes, isProjectFile, matchSidecar } from "./projectFiles";

test("recognizes native documents and still opens legacy databases", () => {
  expect(isProjectFile("/项目/冬季.PODEDIT")).toBe(true);
  expect(isProjectFile("project.sqlite")).toBe(true);
  expect(isProjectFile("project.sqlite-wal")).toBe(false);
  expect(isProjectFile("recording.mkv")).toBe(false);
});

test("pairs unique same-base-name sidecars without guessing between duplicates", () => {
  expect(matchSidecar("/音频/采访.MKV", ["/字幕/采访.srt", "/字幕/前言.txt"])).toBe("/字幕/采访.srt");
  expect(matchSidecar("采访.mkv", ["采访.srt", "采访.txt"])).toBeUndefined();
});

test("distinguishes unmeasured cache from empty and formats an actual size", () => {
  expect(formatCacheBytes(undefined)).toBe("—");
  expect(formatCacheBytes(0)).toBe("0 B");
  expect(formatCacheBytes(1536)).toBe("1.5 KB");
});
