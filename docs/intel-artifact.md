# Intel macOS 验证包

这是 GitHub Actions 的临时制品，不是公开正式发布。由公开仓所有者在 Actions 里从 main 手动运行 **Intel macOS install artifact**；不创建标签、Release 或更新包，不需要发布密钥。GitHub 登录后可下载制品，保留 14 天。记录中的 `sourceSha` 是构建所用提交，`checksums.txt` 用于核对 DMG 的 SHA-256。

仅适用于 Intel Mac。本包采用 ad-hoc 签名，未进行 Apple Developer ID 签名或公证；不要关闭或绕过系统保护。应使用独立的 macOS 测试账号或隔离机器，不要拿本包替换已用的正式版。包没有在线更新渠道，也不含语音模型。本轮不验证模型下载、自动更新、实体音频设备或 Apple Silicon。

构建会只读挂载 DMG，核对 App、CLI、FFmpeg 和 FFprobe 均为 x86_64，校验证书链以外的 ad-hoc 完整性，并用内置媒体工具剪辑合成 WAV、试跑无网络的更新关闭检查和真实 WKWebView 首页。首页探针只报告可见 DOM 在两次动画帧回调后仍可交互，不采集内容或屏幕像素。

FFmpeg 8.1.4 和 FFprobe 是独立的 LGPL 2.1 或以上版本工具；DMG 内和同一制品中提供对应源码和构建脚本。许可文本见 DMG 及应用包中的 FFmpeg 说明。项目自身代码采用 GPL-3.0-only，随包示例的可授权素材按其 CC BY 4.0 署名说明提供。
