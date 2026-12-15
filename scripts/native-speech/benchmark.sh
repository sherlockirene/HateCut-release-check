#!/bin/bash
# No packaging or installation. Use a trusted, already-bound diagnostic CLI
# if supplied; otherwise run the existing offline, temporary source diagnostic.
set -eu
umask 077
repo=$(cd "$(dirname "$0")/../.." && pwd)
if [[ $(uname -s) != Darwin || $(/usr/sbin/sysctl -in sysctl.proc_translated) == 1 ]]; then
  echo '请在 macOS 原生终端运行，不要使用 Rosetta。' >&2; exit 2
fi
if ! command -v python3 >/dev/null || { [[ $(command -v python3) == /usr/bin/python3 ]] && ! xcode-select -p >/dev/null 2>&1; }; then
  echo '需要可用的 Python 3 标准库。旧版 0.1.13 单独安装不能运行此诊断。' >&2; exit 2
fi
exec python3 "$repo/scripts/benchmark-speech-matrix.py" --run "$@"
