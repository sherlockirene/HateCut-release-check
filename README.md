# HateCut

> **ISOLATED RELEASE CHECK ONLY.** This repository and its releases are not the HateCut product. See [verification scope](scripts/release-check/README.md).

**爱播客，恨剪辑。**

HateCut 是一款为 AI 剪辑设计的播客编辑器，面向中文播客和长篇访谈。你在对话里交代剪辑目标，Codex 直接在项目里粗剪、精简对话，或制作金句集锦。

## 工作原理

内置的 [podcast-edit Skill](skills/podcast-edit/SKILL.md) 指导 Codex 选材。Codex 通过 [CLI](docs/cli.md) 读取转写稿，按原话定位音频片段，预览后应用剪辑。不需要听录音，也不用靠截图操作界面。

你可以在同一个项目里试听、调整剪口，原始录音保持不变。

## 快速开始

目前仅提供源码，尚未开放完整语音组件的免登录下载。没有素材时，在桌面首页点击 **体验示例**：打开一份约五分钟的虚构中文双人访谈，直接比较源稿、粗剪和精剪，再继续剪或导出。无需生成素材、安装语音模型或连接 Codex。详见[体验示例](docs/first-edit.md)。

从源码启动（macOS）：安装 Xcode 命令行工具后，在仓库根目录运行 `pnpm run dev`；没有可用的 pnpm 时运行 `bash scripts/bootstrap.sh`。打开示例、导入、试听和导出另需 FFmpeg 和 ffprobe。详见[贡献指南](CONTRIBUTING.md#准备和启动)。

本次源码预览已在 Intel Mac 验证启动、打开示例和导出；Apple Silicon 尚未完成同样的实机验证。

1. 在首页点击 **连接 Codex**，安装内置的剪辑技能。
2. 打开有转写稿的项目。已安装兼容语音组件的用户也可以在本地转写新录音。
3. 在 Codex 对话框输入 `@`，选择 **podcast-edit**，告诉它你想怎么剪。

> 把这期访谈粗剪到 40 分钟左右。同一个故事讲了两遍，保留主持人有追问的那一遍。

这套 AI 工作流会将 CLI 返回的文稿和剪辑结果交给你的 Codex 对话处理，不需要上传原始录音。日常剪辑不需要终端。试听满意后，点击 **导出 WAV**。

## 本地语音处理实测

两台电脑导入的是同一段 **4 小时 58 分 54 秒**的无字幕录音。表中用时为分:秒。

| 实测设备 | 此前实测（开启性能统计） | 最新包实测 |
| --- | ---: | ---: |
| Mac mini（Apple M4，16 GB） | 10:00.9 | 未复测 |
| MacBook Pro（2019，Intel Core i9‑9880H，32 GB） | 35:03.1 | 约 30:08 |

表中计时使用已安装的模型，从导入后首个后台任务启动计到队列结束，包含音频准备、语音检测、转写、字级对齐和补标点，不含剪辑或导出。处理后，你和 AI 可以用同一份带时间戳的文稿，直接按文字删减、重排音频。

## 平台与贡献

目前仅支持 macOS（Apple 芯片和 Intel），暂未提供公开安装包。Windows、Linux、浏览器、iOS 和 Android 在后续计划中。

从源码运行或参与开发，请看[贡献指南](CONTRIBUTING.md)。遇到问题可按[反馈指引](CONTRIBUTING.md#反馈问题)报告；安全问题走[私密报告渠道](SECURITY.md)。

## 源码许可

本项目仅对有权许可的自有代码采用 [GNU GPL 第 3 版](LICENSE)（`GPL-3.0-only`）。第三方代码、随附工具和模型权重适用各自的许可，详见[第三方组件说明](docs/third-party-components.md)。

内置访谈的可授权素材另采用 CC BY 4.0，详见[素材许可与署名](src-tauri/resources/intro-demo/NOTICE.md#示例素材许可)。
