# 第三方组件

以下说明以 [macOS 打包脚本](../scripts/release-mac.mjs)和[组件安装逻辑](../src-tauri/src/components.rs)为准。应用安装包和可选组件包是两种不同的交付物。

| 组件 | 获取方式 |
| --- | --- |
| 基础 FFmpeg 和 ffprobe | 打包时从 FFmpeg 8.1.4 源码构建，作为独立程序放入应用。应用内附许可和[构建脚本](../scripts/build-media-mac.sh)，对应的源码压缩包单独输出。 |
| 完整 FFmpeg 和 ffprobe | 可另选组件源或离线包安装，当前默认源不提供。安装后优先使用完整版。 |
| 前端和 Rust 依赖 | 部分代码会打进应用，例如 React 和内嵌的 SQLite。锁文件还包括开发工具及其他平台依赖，不能直接当作随包清单。 |
| 原生语音运行库 | 在「模型与组件」中另装 ONNX Runtime 和 sherpa-onnx。启用性能测试的 Apple 芯片版会附带测试用的语音程序，但不附带这两份动态库或模型权重。 |
| 语音模型 | 另行安装。配置了[独立组件仓](release-channels.md)时，先从该仓取得签名清单，再按清单下载。该仓还需提供运行库和导出的字级对齐模型。普通构建不预设下载仓。 |

## 安装所需文件

[安装器](../src-tauri/src/components.rs)先验 `speech.json`、`punctuate.json` 和各自的 `.sig`，再按架构、文件名、大小和 SHA-256 下载、校验并试载。组件公钥独立于应用更新公钥。仅提供模型下载链接，或把应用更新仓填入组件源，都不能替代这一步。

- **在线安装**：经审核的组件仓须提供签名清单、本机 `podcast-speech`、两份适配过的动态库及转换后的 `align.onnx`。内置源命中已知版本时，转写模型和词表、标点、语音检测走下表所列上游。
- **离线安装**：[精简包](../scripts/native-speech/lite.mjs)仍含字级对齐和语音检测权重，仅转写和标点权重需另行下载。完整语音包包含全部四种模型。两个包都需核对实际再分发条件。

## 来源核验 · 2026-12-15

以下是公开上游的匿名访问结果，不是再分发授权。表内为 SHA-256 前 12 位，完整固定值见[双架构输入清单](../scripts/native-speech/inputs.lock.json)、[媒体脚本](../scripts/build-media-mac.sh)、[Apple 芯片构建脚本](../scripts/native-speech/arm.sh)和[安装器](../src-tauri/src/components.rs)。未核实的模型不随本项目上传。

| 文件 / 用途 | 核验结果 | 许可及交付条件 |
| --- | --- | --- |
| [FFmpeg 8.1.4 源码](https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz) | 下载摘要 `8155bdaf6640` 匹配。Intel 基础版实际编译出 ffmpeg、ffprobe，报告 LGPL 2.1 或更高版本。 | 本项目调用独立程序。基础和完整配置均未启用 GPL 或 nonfree 选项。每个分发包需保留许可、对应版本源码与构建方法；另核对可选依赖和[官方清单](https://ffmpeg.org/legal.html)。本轮未编译完整版。 |
| [Apple 芯片 SDK：sherpa-onnx 1.13.4 / ONNX Runtime 1.24.4](https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.13.4/sherpa-onnx-v1.13.4-onnxruntime-1.24.4-osx-arm64-shared.tar.bz2) | 下载摘要 `cb4198f8dee4` 匹配。原始动态库须改加载路径、签名，并配套构建语音程序，不能直接代替组件包。 | [sherpa-onnx：Apache-2.0](https://github.com/k2-fsa/sherpa-onnx/blob/v1.13.4/LICENSE)、[ORT：MIT](https://github.com/microsoft/onnxruntime/blob/v1.24.4/LICENSE)。交付时附许可、版权及[第三方声明](https://github.com/microsoft/onnxruntime/blob/v1.24.4/ThirdPartyNotices.txt)，标注修改。 |
| [Intel 验证 SDK：sherpa-onnx 2.0.4 / ONNX Runtime 1.28.2](https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-osx-x64-shared.tar.bz2) | 下载摘要 `c4b5c4748651` 匹配上游。归档中 ORT 的版本字符串为 1.28.2；C API 头文件匹配[诊断脚本](../scripts/native-speech/compare-asr.sh)。现已固定此 SDK，并在 Intel 上重复构建、加载 VAD；不代表与历史发布的组件逐字节相同。 | 核对本版 [Apache-2.0](https://github.com/k2-fsa/sherpa-onnx/blob/v2.0.4/LICENSE)、[MIT](https://github.com/microsoft/onnxruntime/blob/v1.28.2/LICENSE) 和[第三方声明](https://github.com/microsoft/onnxruntime/blob/v1.28.2/ThirdPartyNotices.txt)。 |
| [Silero VAD v6](https://raw.githubusercontent.com/SYSTRAN/faster-whisper/v1.2.1/faster_whisper/assets/silero_vad_v6.onnx) | faster-whisper 1.2.1 中的文件，下载摘要 `4cbf549b8326` 匹配。 | [Silero](https://github.com/snakers4/silero-vad/blob/master/LICENSE) 和 [faster-whisper](https://github.com/SYSTRAN/faster-whisper/blob/v1.2.1/LICENSE) 均为 MIT。保留版权和许可文本。 |
| [SenseVoiceSmall INT8 · 2024-07-17](https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2) | 仅核对 HEAD 和 GitHub 附件摘要 `7d1efa2138a6`，未下载权重。[转换说明](https://k2-fsa.github.io/sherpa/onnx/sense-voice/pretrained.html)指向 `iic/SenseVoiceSmall`。 | [ModelScope](https://www.modelscope.cn/models/iic/SenseVoiceSmall) 标 Apache-2.0；[作者的 Hugging Face 模型卡](https://huggingface.co/FunAudioLLM/SenseVoiceSmall)指向专门模型协议。需确认该转换版本适用条款。 |
| [CT-Transformer 中英标点 INT8 · 2024-04-12](https://github.com/k2-fsa/sherpa-onnx/releases/download/punctuation-models/sherpa-onnx-punct-ct-transformer-zh-en-vocab272727-2024-04-12-int8.tar.bz2) | 仅核对 HEAD 和 GitHub 附件摘要 `c0d5aa5f8eeb`，未下载权重。[转换说明](https://k2-fsa.github.io/sherpa/onnx/punctuation/pretrained_models.html)指向词表大小 272727 的中英文版本。 | [对应模型卡](https://modelscope.cn/models/iic/punc_ct-transformer_zh-cn-common-vocab272727-pytorch/summary) 标 Apache-2.0。仍须确认转换所用修订及其适用声明，不能只引用同系列其他模型。 |
| [FunASR fa-zh · d770164](https://huggingface.co/funasr/fa-zh/tree/d7701644d6e336f093501241beca010519c0986f) | 本项目在 GitHub Actions 将上游 `model.pt`（`f34ede558af8`）导出为 `align.onnx`（`33c708d52023`）。两种架构使用同一文件。 | 来源已核实。复用条件和模型授权范围见下文。 |

交叉核对上游文件目录时，仅比较了原始 `model.pt` 的 SHA-256 元数据，没有下载权重：

- SenseVoiceSmall：ModelScope 文件修订 `70514a3` 和 [Hugging Face 修订 3847d57](https://huggingface.co/FunAudioLLM/SenseVoiceSmall/tree/3847d57b6bdf2dd8875cb1508d2af43d80a16bf7) 的摘要相同（`833ca2dcfdf8`），两边的许可标注却不一致。
- 标点：转换说明指向的 ModelScope 文件修订 `524de49`（`a5818bb9d933`）与 [funasr/ct-punc 修订 d0e55e2](https://huggingface.co/funasr/ct-punc/tree/d0e55e2b8722a78b63705ff443d09c4f86e5d750)（`7176cae922a8`）不是同一文件，不能用后者的模型卡替前者确认许可。

这些摘要不能证明当初导出 INT8 文件时使用了哪份权重。

## fa-zh 字级对齐

**两种架构可复用同一份对齐模型，无需重新转换。** 2026-12-12，GitHub Actions 在 Apple 芯片上执行 [arm.sh](../scripts/native-speech/arm.sh)。日志显示原权重通过校验，模型导出后通过了对齐测试。[转换程序](../scripts/native-speech/export.py)用 FunASR 1.2.7、PyTorch / torchaudio 2.2.2 和 ONNX 1.16.2 加入音频特征提取，导出 opset 17。后续流程取回该次构建产物，验签并试装，未再次转换。

**清单与文件。** [输入记录](../scripts/native-speech/inputs.lock.json)的 `onHold.align.existingExport` 是核验依据，不是可安装的签名清单。本次比对了两份已发布的语音清单和附件元数据，未重新下载模型。

- `manifestEntry` 是两份 `speech.json` 共有的文件条目。`size` 和 `sha256` 对应解压后的 `align.onnx`（158,726,621 字节）；`packed` 是压缩后的长度（146,292,493 字节）。`archive.sha256` 是原附件 `speech-align.onnx.gz` 的摘要，不要填到解压后文件的摘要字段。
- 复用前，先核对压缩包和解压后文件的摘要。若获准公开分发，使用不要求登录的来源；每种架构仍需完整的 `speech.json` 和匹配的 `speech.json.sig`。签名覆盖清单的原始字节。重新压缩后应更新压缩记录；清单有任何改动都须重新签名。不能只发布这个条目或复用另一架构的签名。

**模型署名与许可。** [该修订模型卡](https://huggingface.co/funasr/fa-zh/blob/d7701644d6e336f093501241beca010519c0986f/README.md)注明，使用、复制、修改或分享权重须遵守模型协议。该修订未包含链接指向的 `MODEL_LICENSE`，本次核对的是 [FunASR 官方协议 1.1](https://github.com/modelscope/FunASR/blob/58830eca4012644aac0c3218c3ccc7d98f003fda/MODEL_LICENSE)。构建当时脚本从上游主分支取协议，未锁定文本；这里记录的是核验版本，不是对旧包内协议的逐字节确认。

协议第 1、2 条涵盖权重及衍生物，允许在遵守条款的前提下使用、复制、修改、分享，须注明出处、作者并保留模型名。[组件署名](../scripts/native-speech/NOTICE.md)保留了 FunASR fa-zh、Alibaba Group、模型出处和转换说明。第 3 条另有参考和学习用途表述，第 4–6 条涉及行为限制、违约终止和协议修订。公开前须按[现行条款](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE)确认拟议的桌面剪辑用途及分发范围，并为在线和离线用户提供署名与适用的协议文本。应用源码的 GPL 许可不代替模型协议。

## 无登录首装实测

复测入口、模拟验签与真实推理的区别见[组件验收](component-acceptance.md)。

Intel macOS，初次核验源码 `55ba848`，后续以同一流程复测。在独立空用户目录编译 CLI 和基础媒体工具，随后禁用网络、gh 与系统 FFmpeg 回退。未读取已有组件、工程或录音。

- **语音首装未通过**：默认六项都未安装，未配置组件源。`components setup` 和 `components install --id speech` 返回 `COMPONENT_UNCONFIGURED`。导入 4.524 秒本机合成中文语音后，`speech run` 返回 `SPEECH_CONFIG`，没有产生文字。这不是模型识别结果，也不说明需要用户登录。
- **有稿剪辑通过**：另建工程，导入合成时已知的三句及时间戳，按文字删除中句并导出，再撤销、重新导出。48 kHz 音频从 217,152 帧变为 125,568 帧，撤销后恢复到 217,152 帧，原始音频摘要未变。
- **下一次验收**：在两种架构上分别从空目录开始，使用经审核的匿名签名组件源，确认安装、真实转写、对齐及标点，再直接编辑识别结果并校验导出。本轮未验证 Apple 芯片执行或公开安装包。
