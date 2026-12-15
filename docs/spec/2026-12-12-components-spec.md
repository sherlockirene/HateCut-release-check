# 本机组件与原生推理

本阶段只用短合成样本。复用共享 Rust 服务、现有 JSON 行 worker、sherpa-onnx C API 与 ONNX Runtime。当前队列必须同时提供转写与对齐，先把共享运行时、SenseVoice、fa-zh 和 VAD 作为语音基础包，标点单独安装。FFmpeg 完整版独立选择。用户显式配置优先，卸载恢复原配置和内置工具。

复用系统 curl 的重试和断点续传、OpenSSL 签名校验、SHA256、tempfile 原子切换。仅允许签名清单内的固定文件，按本机架构分发。支持本地目录、HTTPS 和回环测试服务。未对接生产源。复用原生 dialog、Tauri 文件选择器和现有主题，首页管理、编辑页缺模型引导，共享 CLI 命令。

验收：先验证缺少组件命令和界面；签名或哈希损坏保持已有安装；检查版本、安装、更新、暂停恢复、卸载与依赖保护；短音频离线调用四项能力及 CLI 项目流程；完整媒体工具切换并回退。保留原有 Python 配置，不改写用户环境。

## 构建和本机复验

构建端保留权重与 SDK 文件在源码外。目录 INPUT 内含 model.int8.onnx、tokens.txt、punc.onnx、vad.onnx、align.onnx、libonnxruntime.dylib、libsherpa-onnx-c-api.dylib，以及 experiment/c-api.h 和 experiment/ort.h。原型沿用 sherpa-onnx 2.0.4、Silero VAD v6（faster-whisper 批量输入版）和 ONNX Runtime C API 18。使用兼容的 CPU 运行库。详见[原生验证](2026-12-12-native-speech-validation-spec.md)。

对齐模型只在构建机转换。用带 FunASR 1.2.7、Torch 2.2.2、torchaudio 和 onnx 1.16.2 的构建环境，在 INPUT 内运行 export.py，环境变量 S 指向 fa-zh 的父目录。运行时按模型路径启动原生进程，复用 Rust 队列、超时和取消处理。

```sh
MEDIA=$(bash scripts/build-media-mac.sh full)
node scripts/native-speech/package.mjs "$INPUT" "$OUT" "$SIGNING_KEY" 1.0.1 "$MEDIA"
node scripts/native-speech/check-worker.mjs "$OUT/build" "$SAMPLE"
node scripts/native-speech/verify.mjs "$CLI" "$OUT" "$SAMPLE"
```

SAMPLE 使用[原生验证](2026-12-12-native-speech-validation-spec.md)的第一句，Tingting 合成「大家好，欢迎收听今天的播客。我们来聊一聊，怎样剪辑一段录音。」后转换为 16 kHz 单声道 PCM16。CLI 传入构建后的 podcastctl 绝对路径。verify 仅在 127.0.0.1 临时监听，使用临时 HOME，退出后清理。

内测组件签名使用本机独立 RSA 私钥，仓库仅放公钥 components-public.pem。每次更换公钥需要同步构建应用和 CLI。不要把私钥、原始模型或 build 目录发布到组件源。完整工具采用 FFmpeg 默认内置编解码器，关闭网络和外部库自动检测，未捆绑第三方可选编码器。对外分发前还需核对模型、运行时及媒体工具许可与来源，正式密钥和托管另行配置。

## 验证记录

- 新增前失败验证为首页缺少「模型与组件」、CLI 提示缺少 --project、inspect 返回 UNKNOWN_COMMAND。前端 143 项和 Rust 103 项测试通过。
- Intel Mac 使用 6.67 秒合成样本验证。转写、对齐、标点和 VAD 在禁止网络与子进程条件下各连续调用两次。项目任务通过原有 CLI 完成带标点的 29 字文稿。模拟 HTTP 传输在 65536 字节暂停后续传，错误签名拒绝，损坏更新保留旧版，成功更新、依赖保护和卸载通过。
- 本次不包含真实长录音、Apple Silicon 验收和公网发布。保留原有 Python 兼容路径。版本更新由用户主动发起，更新前应结束使用对应组件的任务。
- 0.1.2 x64 DMG 为 12,436,420 字节。通过签名、SHA256、挂载后媒体测试、复制启动和单实例聚焦。使用从 DMG 复制的 CLI 对 1.0.1 组件再次执行 verify.mjs，续传、更新失败保留旧版、离线文稿、成功更新和移除均通过。未进行界面人工点击验收。
