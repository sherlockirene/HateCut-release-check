#!/bin/bash
# Developer only. No downloaded headers, modified components or saved settings.
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."
fail() { echo "$1" >&2; exit 2; }
[[ $(uname -s) == Darwin ]] || fail "需要 macOS 和本地开发工具。"
mode=--compare-asr-threads
define=-DPODCAST_ASR_TRACE
extra=()
unset PODCAST_DIAG_FA
if [[ ${1:-} == --compare-pipeline || ${1:-} == --compare-pipeline-seek || ${1:-} == --pipeline-matrix ]]; then
  mode=$1
  if [[ $mode == --pipeline-matrix ]]; then
    [[ -n ${2:-} ]] || fail "指定要比较的流水参数，如 144,244,144j,244j。"
    export PODCAST_DIAG_FA=4
    shift
  else
    [[ ${2:-} =~ ^(1|2|4)$ ]] || fail "指定多级队列的对齐线程数 1、2 或 4。"
    export PODCAST_DIAG_FA="$2"
    shift 2
  fi
  define=-DPODCAST_PIPELINE_TRACE
  ort=${ORT_HEADER_DIR:-"$HOME/Library/Caches/podcast-desktop/native-ai-check/experiment"}
  [[ -f "$ort/ort.h" && $(/usr/bin/shasum -a 256 "$ort/ort.h" | cut -d' ' -f1) == 1e12ca259f96f6311bc7a4f66d8c61a7c158eeb1c341dd39be9dd1ebf1ef5b75 ]] ||
    fail "需要与原生构建一致的本地 ort.h。"
  extra=("-I$ort")
fi
if [[ $mode == --compare-asr-threads && ${1:-} == --profile-ort ]]; then
  mode=--profile-ort
  shift
fi
support="$HOME/Library/Application Support/com.podcasteditor.desktop"
dir="$support/components"
slot=$(cat "$dir/runtime.active") || fail "缺少已安装的原生运行库。"
[[ "$slot" =~ ^runtime-[[:alnum:]-]+$ ]] || fail "运行库指针无效。"
runtime="$dir/$slot"
[[ -d "$runtime" && ! -L "$runtime" ]] || fail "运行库目录无效。"
for file in libonnxruntime.dylib libsherpa-onnx-c-api.dylib; do
  [[ -f "$runtime/$file" && ! -L "$runtime/$file" ]] || fail "运行库不完整。"
done

# Use a matching developer header. The app's existing local sherpa package may
# already provide one. Do not run Python or fall back to the Python worker.
headers=${SHERPA_C_API_DIR:-}
if [[ -z "$headers" ]]; then
  shopt -s nullglob
  candidates=("$support"/speech/sensevoice-python/lib/python*/site-packages/sherpa_onnx/include/sherpa-onnx/c-api)
  [[ ${#candidates[@]} == 1 ]] || fail "请通过 SHERPA_C_API_DIR 指定匹配当前运行库的可信 c-api.h 所在目录。"
  headers=${candidates[0]}
  version=$(/usr/bin/strings "$runtime/libsherpa-onnx-c-api.dylib" | /usr/bin/awk '/^[0-9]+\.[0-9]+\.[0-9]+$/ && !seen++ {print}')
  [[ -n "$version" && -d "$headers/../../../../sherpa_onnx-$version.dist-info" ]] ||
    fail "本机头文件和运行库版本不匹配，请指定 SHERPA_C_API_DIR。"
fi
[[ -f "$headers/c-api.h" ]] || fail "找不到匹配的 c-api.h。"
# Matrix builds vary actual worker settings, so never silently mix a local
# Intel header with another ABI (including an explicit SHERPA_C_API_DIR).
if [[ $mode == --pipeline-matrix ]]; then
  version=$(/usr/bin/strings "$runtime/libsherpa-onnx-c-api.dylib" | /usr/bin/awk '/^[0-9]+\.[0-9]+\.[0-9]+$/ && !seen++ {print}')
  sha=$(/usr/bin/shasum -a 256 "$headers/c-api.h" | cut -d' ' -f1)
  case "$version:$sha" in
    2.0.4:584fab7e0a2e5efc2655fcf181f5949bf2fb506fbec0994c042cdf57b3ed277b|1.13.4:587e1039cc4ee242169494f3c0ba5baecc22482341168d88d57db965e1e77fa9) ;;
    *) fail "本机 sherpa-onnx 运行库与已验证的诊断头文件不匹配。" ;;
  esac
fi

base=$(/usr/bin/mktemp -d /private/tmp/podcast-asr-trace.XXXXXXXX)
cleanup() {
  if [[ "$base" == /private/tmp/podcast-asr-trace.???????? && -O "$base" && ! -L "$base" ]]; then
    /bin/rm -rf -- "$base"
  fi
}
trap cleanup EXIT
worker="$base/podcast-speech-diag"
if [[ -n ${PODCAST_DIAG_FA:-} ]]; then worker="$base/podcast-speech"; fi
/usr/bin/clang++ -std=c++17 -fobjc-arc -O2 -framework Foundation "$define" \
  scripts/native-speech/worker.mm -I"$headers" ${extra[@]+"${extra[@]}"} -L"$runtime" \
  -lsherpa-onnx-c-api -lonnxruntime "-Wl,-rpath,$runtime" -o "$worker"
export PODCAST_DIAG_ASR_PROGRAM="$worker"
export PODCAST_DIAG_ASR_RUNTIME="$runtime"
export PODCAST_DIAG_ASR_SHA256
PODCAST_DIAG_ASR_SHA256=$(/usr/bin/shasum -a 256 "$worker" | cut -d' ' -f1)
# No reusable production binary is replaced. A dedicated build may reuse its own target.
export CARGO_TARGET_DIR="${PODCAST_DIAG_TARGET:-$base/target}"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build --locked --offline --manifest-path src-tauri/Cargo.toml --bin podcastctl -j3
"$CARGO_TARGET_DIR/debug/podcastctl" perf speech --backend onnx "$mode" "$@"
