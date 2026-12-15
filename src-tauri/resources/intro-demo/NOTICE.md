# 《街角的声音》示例素材来源

本目录只交付原创虚构台词、合成的普通话访谈成品和逐段时间记录；不含用户录音、真实访谈、语音模型、音色权重或个人数据。两位说话人是虚构角色，试听中没有使用 Apple 系统语音。

## 示例素材许可

HateCut 项目将有权许可的示例贡献按 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 提供：`script.json` 中的虚构台词、`timing.json` 中的分段和计时数据，以及制作完成的 `recording.flac`。复用时请署名「HateCut ·《街角的声音》」，保留来源和许可链接，并注明改动。

此授权不涵盖上游模型、音色权重、引擎、第三方权益或应用源码。上游许可和署名如下；项目自有代码仍适用 [GPL-3.0-only](../../../LICENSE)。

## 合成来源

- 合成使用 [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx/tree/v2.0.4) 及其 [Kokoro v1.1 多语种 ONNX 包](https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-multi-lang-v1_1.tar.bz2)。取得的归档 SHA-256 为 `b78e1ac42b852e839cceaafbe88f66806bf5860992d1d7b9a3f2ad1198427aed`，其中模型 ONNX 的 SHA-256 为 `99db0bc8fd0c5033d249fe922db16768b71b4a6b26cfd93d206fbf66c76efb5f`。
- 上游为 [hexgrad/Kokoro-82M-v1.1-zh，固定修订 01e7505](https://huggingface.co/hexgrad/Kokoro-82M-v1.1-zh/tree/01e7505bd6a7a2ac4975463114c3a7650a9f7218)，模型包许可为 [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0)。阿岚使用 `zm_009`，核对的上游音色 SHA-256 为 `eff75f26089f9f986b547985a420f901661057a951088ac7c7d8473a8d6327bd`；麦穗使用 `zf_001`，SHA-256 为 `9bdc9a87e13e9bb1ea3e7803259c2ecbfebaeeb2ff80b5d0c76df1a464c1c962`。两份音色向量与实际包中的对应项一致，未随样稿分发。
- 按 [台词](script.json) 的原始顺序在本机逐句合成，语速参数为 1.115，每句末尾约保留 190 毫秒停顿。交付音频从 24 kHz PCM 逐段重采样为 48 kHz，拼接后编码为无损单声道 FLAC；没有做二次变速。`timing.json` 按每句的实际音频帧编写，不是语音识别模型对时间的估计。
- `recording.flac` 共 15,156,168 帧，约 5 分 15.75 秒，SHA-256 为 `559f34d40b5fb3e4aa1144a6ed1ec8a6b704e171ea4b0614ec08e8f68793d432`。验证解码后的 PCM 与封装前逐字节一致。初始打开的是 14,205,196 帧的精剪快照，约 4 分 55.94 秒；完整录音仍保留。

此说明仅对应本示例，不是对其它模型或语音组件授权的判断。
