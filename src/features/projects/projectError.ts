export function projectError(error: unknown) {
  if (typeof error === "object" && error && "message" in error) return String(error.message);
  return typeof error === "string" ? error : "无法访问本地项目，请重试。";
}
