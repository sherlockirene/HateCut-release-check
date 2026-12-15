export type Appearance = "system" | "light" | "dark";

export function readAppearance(storage: Pick<Storage, "getItem">): Appearance {
  const value = storage.getItem("appearance");
  return value === "light" || value === "dark" ? value : "system";
}

export function saveAppearance(value: Appearance, storage: Pick<Storage, "setItem">) {
  storage.setItem("appearance", value);
}

export function applyAppearance(
  root: { classList: Pick<DOMTokenList, "toggle"> },
  choice: Appearance,
  systemDark: boolean,
) {
  root.classList.toggle("dark", choice === "dark" || (choice === "system" && systemDark));
}
