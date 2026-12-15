#!/bin/bash
set -euo pipefail
source "$(dirname "$0")/source-tools.sh"
cd "$source_tools_root"

if [[ $# -lt 2 ]]; then
  echo "Usage: bash scripts/with-source-tools.sh {node|rust|desktop} command [arguments]" >&2
  exit 2
fi
case "$1" in
  node|desktop) source_prepare "$1" dependencies ;;
  rust) source_prepare rust tools-only ;;
  *) echo "未知工具范围：$1" >&2; exit 2 ;;
esac
shift
exec "$@"
