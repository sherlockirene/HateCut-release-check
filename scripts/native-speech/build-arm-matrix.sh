#!/bin/bash
# CI only. Build against the same pinned ABI as the signed ARM 1.0.3 component.
# No model weights, headers or copies of the libraries enter the application.
set -euo pipefail
[[ $(uname -m) == arm64 && $GITHUB_ACTIONS == true && $GITHUB_EVENT_NAME == push ]]
[[ $GITHUB_REF =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+(-beta\.[1-9][0-9]*)?$ ]]
repo=$PWD
cd "$1"
fetch() {
  curl --retry 3 --proto '=https' --proto-redir '=https' -fsSL "$1" -o "$2"
  echo "$3  $2" | shasum -a 256 -c -
}
sdk=sherpa-onnx-v1.13.4-onnxruntime-1.24.4-osx-arm64-shared
fetch "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.13.4/$sdk.tar.bz2" abi.tbz \
  cb4198f8dee474d16e3ff98a4cd2448e3a9a10195a4809e13b738934beab4aad
fetch https://raw.githubusercontent.com/microsoft/onnxruntime/v1.18.0/include/onnxruntime/core/session/onnxruntime_c_api.h ort.h \
  1e12ca259f96f6311bc7a4f66d8c61a7c158eeb1c341dd39be9dd1ebf1ef5b75
tar xf abi.tbz "$sdk/include/sherpa-onnx/c-api/c-api.h" "$sdk/lib"
cp "$sdk/include/sherpa-onnx/c-api/c-api.h" c-api.h
mkdir runtime
cp -L "$sdk/lib/"{libonnxruntime.dylib,libsherpa-onnx-c-api.dylib} runtime/
install_name_tool -id @rpath/libonnxruntime.dylib runtime/libonnxruntime.dylib
install_name_tool -id @rpath/libsherpa-onnx-c-api.dylib \
  -change @rpath/libonnxruntime.1.24.4.dylib @loader_path/libonnxruntime.dylib runtime/libsherpa-onnx-c-api.dylib
for lib in runtime/*.dylib; do codesign --force --sign - "$lib"; done
export MACOSX_DEPLOYMENT_TARGET=14.0
clang++ -std=c++17 -fobjc-arc -O2 -framework Foundation \
  -DPODCAST_PIPELINE_TRACE -DPODCAST_ARM_MATRIX \
  "$repo/scripts/native-speech/worker.mm" -I. -Lruntime \
  -lsherpa-onnx-c-api -lonnxruntime -Wl,-rpath,@executable_path/runtime -o podcast-speech
codesign --force --sign - podcast-speech
codesign --verify --strict podcast-speech
test "$(./podcast-speech --matrix-runtime)" = "1.13.4/1.24.4"
