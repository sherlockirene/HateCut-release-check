#!/bin/bash
set -euo pipefail
test "$(uname -m)" = arm64
repo=$PWD
root=$(mktemp -d)
cd "$root"
fetch() {
  curl --retry 3 --proto '=https' --proto-redir '=https' -fsSL "$1" -o "$2"
  echo "$3  $2" | shasum -a 256 -c -
}
hf=https://huggingface.co/funasr/fa-zh/resolve/d7701644d6e336f093501241beca010519c0986f
mkdir fa-zh experiment
fetch "$hf/example/asr_example.wav" example.wav 2ffa478de2cd570dd54e8762008cd6bbde9871fd79757f1cdbbec7d6b7b49274
fetch "$hf/model.pt" fa-zh/model.pt f34ede558af831fb504206b25f1c2f27ca2f77753c26c4dd38d03323153b6f73
fetch "$hf/config.yaml" fa-zh/config.yaml bf673207f2a2e2263403d64adec49666166c047dc74bc03153b0e7882f8d09b4
fetch "$hf/configuration.json" fa-zh/configuration.json fbb37220a629e1eb5468c8486fcd5f5650bc0817b28551530e5485db41662c73
fetch "$hf/am.mvn" fa-zh/am.mvn 29b3c740a2c0cfc6b308126d31d7f265fa2be74f3bb095cd2f143ea970896ae5
fetch "$hf/tokens.json" fa-zh/tokens.json 2b20c2b12572d682afff84ce1c8d560f67b8b32a4c1f21567411d141ed352127
S=$root python "$repo/scripts/native-speech/export.py"
base=https://github.com/k2-fsa/sherpa-onnx/releases/download
lib=sherpa-onnx-v1.13.4-onnxruntime-1.24.4-osx-arm64-shared
fetch "$base/v1.13.4/$lib.tar.bz2" libs.tbz cb4198f8dee474d16e3ff98a4cd2448e3a9a10195a4809e13b738934beab4aad
tar xf libs.tbz
cp "$lib/include/sherpa-onnx/c-api/c-api.h" experiment/
cp -L "$lib/lib/"{libonnxruntime.dylib,libsherpa-onnx-c-api.dylib} .
install_name_tool -id @rpath/libonnxruntime.dylib libonnxruntime.dylib
install_name_tool -change @rpath/libonnxruntime.1.24.4.dylib @loader_path/libonnxruntime.dylib libsherpa-onnx-c-api.dylib
fetch https://raw.githubusercontent.com/microsoft/onnxruntime/v1.18.0/include/onnxruntime/core/session/onnxruntime_c_api.h experiment/ort.h 1e12ca259f96f6311bc7a4f66d8c61a7c158eeb1c341dd39be9dd1ebf1ef5b75
asr=sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17
punc=sherpa-onnx-punct-ct-transformer-zh-en-vocab272727-2024-04-12-int8
fetch "$base/asr-models/$asr.tar.bz2" asr.tbz 7d1efa2138a65b0b488df37f8b89e3d91a60676e416f515b952358d83dfd347e
fetch "$base/punctuation-models/$punc.tar.bz2" punc.tbz c0d5aa5f8eeb686032345e180bedf39319dc2e0556781c6264bcadba8328a6e1
tar xf asr.tbz
tar xf punc.tbz
cp "$asr/"{model.int8.onnx,tokens.txt} .
cp "$punc/model.int8.onnx" punc.onnx
fetch https://raw.githubusercontent.com/SYSTRAN/faster-whisper/v1.2.1/faster_whisper/assets/silero_vad_v6.onnx vad.onnx 4cbf549b8326f60f80f2536d9eefeb450a9abe83365a098031c89719f1be17d2
cd "$repo"
export MACOSX_DEPLOYMENT_TARGET=14.0
node scripts/native-speech/package.mjs "$root" "$root/out" --unsigned 1.0.3
node scripts/native-speech/check-worker.mjs "$root/out/build" "$root/example.wav" 欢迎大家来到摸哒社区进行体验
mkdir -p prepared/Notices manifests
cp "$root/out/"*.gz "$root/out/"*.json prepared/
cp prepared/*.json manifests/
cp "$root/example.wav" manifests/
cp scripts/native-speech/NOTICE.md prepared/
for path in modelscope/FunASR/main/MODEL_LICENSE snakers4/silero-vad/master/LICENSE k2-fsa/sherpa-onnx/v1.13.4/LICENSE microsoft/onnxruntime/v1.24.4/LICENSE microsoft/onnxruntime/v1.24.4/ThirdPartyNotices.txt SYSTRAN/faster-whisper/v1.2.1/LICENSE; do
  curl --retry 3 -fsSL "https://raw.githubusercontent.com/$path" -o "prepared/Notices/${path//\//_}"
done
