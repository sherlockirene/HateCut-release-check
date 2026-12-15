#!/bin/bash
# Source entry point when Node/pnpm are not on the caller's PATH.
set -euo pipefail
source "$(dirname "$0")/source-tools.sh"
cd "$source_tools_root"

mode=start
case "${1:-}" in
  "") ;;
  --prepare|--check-tools) mode=$1; shift; [[ $# = 0 ]] || { echo "不接受额外参数。" >&2; exit 2; } ;;
  --) mode=pnpm; shift; [[ $# -gt 0 ]] || { echo "请在 -- 后给出 pnpm 命令。" >&2; exit 2; } ;;
  *) echo "用法：bash scripts/bootstrap.sh [--prepare | --check-tools | -- <pnpm 命令>]" >&2; exit 2 ;;
esac

source_require_macos
if [[ $mode == --check-tools ]]; then
  source_prepare all tools-only
  echo "工具就绪：Node $(node --version)，pnpm $(pnpm --version)，$(cargo --version)。"
  exit 0
fi
source_prepare all dependencies
if [[ $mode == --prepare ]]; then exit 0; fi
if [[ $mode == pnpm ]]; then exec pnpm "$@"; fi
if ! command -v ffmpeg >/dev/null || ! command -v ffprobe >/dev/null; then
  echo "未检测到 FFmpeg / ffprobe：可以启动界面，媒体操作和部分测试仍需安装它们。" >&2
fi
exec pnpm run dev
