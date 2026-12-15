# 维护手册

首次启动和测试见[贡献指南](../CONTRIBUTING.md)。这里收录维护者需要的操作，普通剪辑不需要执行。

## 命令清单

日常项目脚本自动准备需要的固定工具和依赖，不用先执行准备命令。缺少能运行的全局 pnpm 时，把下表中的 `pnpm <命令>` 写成 `bash scripts/bootstrap.sh -- <命令>`。下表不是一组要连续运行的命令。

| 命令 | 作用和前提 |
| --- | --- |
| `pnpm dev`、`pnpm dev:web` | 前者启动桌面开发版并请求退出正在运行的应用；后者只启动网页开发服务器，不提供完整原生功能。 |
| `pnpm test`、`pnpm lint:styles`、`pnpm run build` | 测试、样式检查和网页构建。测试需 Git；不需要签名、模型或安装包。 |
| `pnpm preview`、`pnpm storybook`、`pnpm build-storybook` | 预览已构建网页、查看虚构组件场景，或生成静态组件预览。不会启动桌面编辑器。 |
| `pnpm product:name "名称"`、`pnpm product:icon [PNG]` | 更新仓库内品牌文件，按下文要求准备名称或图标。 |
| `pnpm clean:rust --dry-run`、`pnpm clean:rust` | 前者只预览；后者清空默认 `src-tauri/target/` 的调试和发布产物，不保留最近构建。直接从 VS Code 执行也会在此脚本内寻找 rustup 安装的 Cargo。 |
| `pnpm tauri --version` | 查看桌面工具版本。其他 Tauri 子命令作用不同，尤其不要把 `build` 当成普通测试。 |
| `pnpm live:demo` | macOS 开发诊断演示；可能启动开发版并操作当前打开的预览，不是日常启动或测试。 |
| `pnpm bundle:mac`、`pnpm release:mac` | 显式打包入口，要有 macOS 构建工具和相应发布配置；普通启动不会运行。 |
| `pnpm release:preview`、`pnpm release:upload`、`pnpm release:publish` | 发布维护者入口，需已有产物及对应发布配置；preview 不上传，upload 会上传，publish 会先打包再上传。不要用它们验证普通源码安装。 |

## 组件预览与诊断

- `pnpm storybook` 在本机启动组件预览（默认端口 6006）。主题可在工具栏切换。「文稿工作区」默认提供 30 秒虚构对话，合并轨和两条独立轨用不同音调模拟话轮，非人声。可在「从一处剪口开始」删除预选口头语、试听并撤销。
- 如需本机自备素材，用 `scripts/prepare_workbench_audio.py` 在仓库外生成专用夹具目录，把 `PODCAST_PREVIEW_DIR` 指向该目录。仅本机 `storybook dev --host localhost` 挂载整个目录，勿放入其他文件或分享本机预览。静态构建不复制该目录或 `public/`，共享预览请使用内置虚构样稿。
- 语音性能矩阵、执行时间线和窗口演示见 [CLI 诊断命令](cli.md#语音预读性能对比独立进程不接管桌面)。默认剪辑验证不依赖这些诊断工具。
- 本地语音开发见[组件规格](spec/2026-12-12-components-spec.md)与 [CLI 语音任务](cli.md#本地语音任务)。`python3 scripts/configure-speech.py --help` 用于自备模型和 Python 兼容环境。内测的原生语音组件不需要 Python。

## 产品名和图标

```sh
pnpm product:name "新名称"
pnpm product:icon "/路径/新图标.png"
```

改名同步应用和窗口名、网页标题、README 标题及 CLI 安装路径示例，不更改应用标识、数据路径或 `.podedit` 关联扩展名。应用内更新沿用原安装路径，Finder 文件名不一定跟着变。

图标使用铺满画布、边长 512–4096 像素、最大 20 MiB 的正方形 PNG。建议至少 1024 像素，不预留透明外边距，不预切圆角。源图为 `app-icon.png`。不给路径会从源图重生成。两条命令都不会打包、发布或替换已安装应用。

## 构建产物占用空间

先运行 `pnpm run clean:rust --dry-run` 查看范围。确认退出开发版和构建进程后，再决定是否执行 `pnpm run clean:rust` 清除 `src-tauri/target/`。它会清除目录内的调试和发布产物，下一次构建耗时更长；不会清理独立项目或原始录音。

## 构建、发布和卸载

- 普通构建不启用自动更新，也不需要签名密钥。应用更新和模型下载分别配置，见[构建和更新渠道](release-channels.md)。
- 分发前核对[第三方组件](third-party-components.md)、更新签名和安装路径，单独完成[无登录组件验收](component-acceptance.md)。不要提交签名私钥或发布凭据。
- [存储与卸载命令](cli.md#macos-存储与卸载)区分可重建缓存、组件及工程数据。重置或卸载前先备份应用内部工程和媒体副本。
