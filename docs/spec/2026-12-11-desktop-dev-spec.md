# 从仓库根目录启动桌面开发

在 podcast-desktop 根目录执行 pnpm dev。复用 Tauri CLI 的 dev 监视器、Vite React 热更新和 Cargo 增量缓存。独立的 dev:web 供 beforeDevCommand 使用，避免递归。首次缺少前端依赖时按锁文件安装，优先使用系统 Rust 并兼容 rustup 默认目录。

启动前检查环境，再请求当前用户的 Podcast Editor 退出，等待旧实例及其开发端口释放。仅匹配桌面程序，保留 CLI、Storybook、模型进程与其他端口所有者。无法安全关闭时报告原因，不强杀。重复启动、无关进程、占用端口、脚本配置和前端构建均需验证。
