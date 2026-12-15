import { expect, test, vi } from "vitest";
import { applyAppearance, readAppearance, saveAppearance } from "./appearance";

test("defaults to system and remembers an explicit choice", () => {
  const storage = { getItem: vi.fn((): string | null => null), setItem: vi.fn() };
  expect(readAppearance(storage)).toBe("system");
  storage.getItem.mockReturnValue("unsupported");
  expect(readAppearance(storage)).toBe("system");
  saveAppearance("dark", storage);
  expect(storage.setItem).toHaveBeenCalledWith("appearance", "dark");
  storage.getItem.mockReturnValue("dark");
  expect(readAppearance(storage)).toBe("dark");
});

test("resolves system changes and honors a fixed choice", () => {
  const toggle = vi.fn();
  const root = { classList: { toggle } };
  applyAppearance(root, "system", true);
  expect(toggle).toHaveBeenLastCalledWith("dark", true);
  applyAppearance(root, "system", false);
  expect(toggle).toHaveBeenLastCalledWith("dark", false);
  applyAppearance(root, "light", true);
  expect(toggle).toHaveBeenLastCalledWith("dark", false);
  applyAppearance(root, "dark", false);
  expect(toggle).toHaveBeenLastCalledWith("dark", true);
});
