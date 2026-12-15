# 参与开发

## 准备和启动

支持 macOS（Apple 芯片和 Intel）。先安装一次 [Xcode 命令行工具](https://v2.tauri.app/zh-cn/start/prerequisites/#macos)（终端输入 `xcode-select --install`，完成系统提示），然后取得源码。第一次启动需要网络、可写的用户缓存和足够的编译空间，不需要 Homebrew、GitHub 登录或签名密钥。

在仓库根目录启动。已有可运行的 pnpm（包括 VS Code 里的旧 Node 环境）：

```sh
pnpm run dev
```

没有 pnpm，或它本身无法启动：

```sh
bash scripts/bootstrap.sh
```

两个入口都自动选用仓库声明的 Node.js、pnpm 和 Rust 版本，准备缺少的工具，按锁文件安装缺少或过期的前端依赖，再启动开发版。工具从官方来源按固定校验值下载到用户缓存，后续启动复用；不改全局 PATH、终端启动文件或已有工具版本。

默认的开发启动会在同一构建目录准备桌面程序和它需要的 `podcastctl`。只启动开发版不会运行 Codex 或安装技能；在首页点击「连接 Codex」才会安装随此版本提供的技能和 CLI。

先保存正在编辑的项目：开发启动会请求退出正在运行的应用（包括安装版）。React/CSS 自动刷新，Rust 改动会重编译并重启开发版。按 Ctrl+C 结束。

- `--prepare` 只准备工具和依赖，不启动窗口；`--check-tools` 不安装前端依赖。两者都是可选的，不需要先跑。
- `pnpm test`、`pnpm run build` 等项目脚本也会自动准备所需环境；没有能运行的 pnpm 时用 `bash scripts/bootstrap.sh -- test` 或对应命令。直接输入的全局 `node`、`pnpm install` 不经过项目脚本。
- 旧版 pnpm 可能在项目脚本运行前显示 Node 版本警告。脚本会切换到固定子进程，不改当前终端；若外层 pnpm 因本机设置拒绝进入项目脚本，改用上面的 Bash 入口。
- FFmpeg 和 ffprobe 用于打开桌面示例、本地媒体操作及 Rust 媒体测试。它们不由脚本全局安装；如果你已用 Homebrew，可用 `brew install ffmpeg`。只启动桌面首页或查看 Storybook 组件不需要它们。
- 想实际验证编辑和导出，可在桌面打开[内置示例项目](docs/first-edit.md)。不需要安装语音模型或用真实工程测试。

## 开发入口

| 路径 | 读什么 |
| --- | --- |
| `src/` | React 界面和系统调用接口 |
| `src-tauri/src/` | 桌面命令、项目数据、音频处理和 CLI |
| `src-tauri/tests/` | 项目、媒体和 CLI 跨模块测试 |
| `skills/` | AI 剪辑技能和操作约定 |
| `docs/` | 用户、开发和设计文档 |

跨界面与 CLI 的编辑规则放在共享的项目逻辑里。[架构说明](docs/architecture.md)和[仓库约定](AGENTS.md)提供更具体的入口。[维护手册](docs/maintenance.md)收录组件预览、品牌替换、诊断和发布说明。

## 验证改动

```sh
bash scripts/bootstrap.sh -- build
bash scripts/test-contributor.sh
```

第一条准备工具、按锁文件安装前端依赖并构建。最后一条在 macOS 构建桌面程序和 CLI，用合成音频跑 Rust 和 CLI 回归，不启动应用、不需要语音模型或发布权限。默认隔离 Cargo 环境，需要访问 crates.io；本地已有依赖可用 `bash scripts/test-contributor.sh --cached`。运行 `bash scripts/bootstrap.sh -- test` 验证前端和仓库命名、目录及依赖规则（需要 Git），包括还没暂存的新文件。

没有 `.git` 的源码 ZIP 也会检查 Shell 源码；需要完整的目录和依赖边界验收时，请使用 Git 克隆。

测试入口按用途见[维护手册的命令清单](docs/maintenance.md#命令清单)。涉及 CLI 行为时，同时更新[命令参考](docs/cli.md)与相关契约测试。Rust 格式检查与诊断特性见[架构约定](docs/architecture.md#rust-工具链与回归)。

提交时附上复现步骤、实际结果和你跑过的测试。媒体或项目问题优先用合成音频复现，不要提交个人录音、真实项目、日志、模型、安装包或凭据。遇到涉及私有组件的故障，请说明是哪一步，不要上传凭据。

## 反馈问题

可在公开仓的 Issues 中反馈一般问题。写明应用版本或源码提交、macOS 版本、Intel 或 Apple 芯片、操作步骤、预期和实际结果。如果与音频或文稿有关，尽量用[内置示例](docs/first-edit.md)重现，只附必要且已脱敏的错误信息。不要附真实项目、私人录音和原稿、完整日志或凭据。

安全漏洞或涉及未经授权访问的问题，请按[安全反馈指引](SECURITY.md)私下报告，不要放进公开 Issue。
