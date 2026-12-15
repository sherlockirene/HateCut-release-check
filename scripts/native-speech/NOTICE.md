# Apple Silicon 本地语音组件

适用于 macOS 14 及以上。解压后在「模型与组件」选择本目录，先安装语音，再安装标点。精简版需访问 GitHub 上游下载标准权重，完整包可离线安装。完整 FFmpeg 独立于语音组件。

- [SenseVoiceSmall](https://huggingface.co/FunAudioLLM/SenseVoiceSmall) / FunAudioLLM，Alibaba Group。使用 sherpa-onnx 的 INT8 ONNX 版本。
- [FunASR fa-zh](https://huggingface.co/funasr/fa-zh/tree/d7701644d6e336f093501241beca010519c0986f)，原模型作者：Alibaba Group。HateCut 将原权重转换为 `align.onnx`，加入音频特征提取和对齐预测输出。模型及衍生权重适用 [FunASR 模型协议](https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE)，不随应用源码改用 GPL。
- [CT-Transformer](https://k2-fsa.github.io/sherpa/onnx/punctuation/pretrained_models.html) / Alibaba Group。使用 sherpa-onnx INT8 标点模型。
- [Silero VAD](https://github.com/snakers4/silero-vad) / Silero Team。使用 SYSTRAN faster-whisper 1.2.1 的 ONNX 版本。
- [sherpa-onnx 1.13.4 和 Microsoft ONNX Runtime 1.24.4](https://github.com/k2-fsa/sherpa-onnx/releases/tag/v1.13.4) 使用相对加载路径与本地签名。许可及第三方声明见 Notices。
