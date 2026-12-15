# 清理 Rust 构建产物

通过 `pnpm run clean:rust` 使用 Cargo 清理本仓库的 `src-tauri/target/`，包括 Rust CLI、Tauri 安装包和增量构建文件。追加 `--dry-run` 可预览待删除产物。下次构建会重新生成这些文件。

验收时先对工作仓库预演，再在隔离的临时仓库实际清理一次，验证编译产物消失，工程文件、音频和前端构建目录仍可读取。复用 Cargo 自带的清理命令。
