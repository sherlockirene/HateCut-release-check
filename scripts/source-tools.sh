# Process-local tool resolution and preparation; never edits a shell profile.
source_tools_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
source_node_pin=$(tr -d '[:space:]' < "$source_tools_root/.node-version")
source_pnpm_pin=$(sed -nE 's/^[[:space:]]*"packageManager":[[:space:]]*"pnpm@([0-9.]+)".*/\1/p' "$source_tools_root/package.json")
source_rust_pin=$(sed -nE 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"([0-9.]+)".*/\1/p' "$source_tools_root/rust-toolchain.toml")
source_rustup_pin=1.29.3
source_tools_cache=${HATECUT_TOOLS_CACHE:-${XDG_CACHE_HOME:-$HOME/Library/Caches}/HateCut/source-tools}
case "$(uname -m)" in
  arm64|aarch64) source_arch=arm64; source_rust_arch=aarch64 ;;
  x86_64) source_arch=x64; source_rust_arch=x86_64 ;;
  *) source_arch=unknown; source_rust_arch=unknown ;;
esac
source_os=$(uname -s | tr '[:upper:]' '[:lower:]')
source_node_dir="$source_tools_cache/node-$source_node_pin-$source_os-$source_arch"
source_pnpm_dir="$source_tools_cache/pnpm-$source_pnpm_pin"
source_rust_dir="$source_tools_cache/rustup-$source_rustup_pin-$source_os-$source_rust_arch"

source_node_path() {
  if [[ -x "$source_node_dir/bin/node" ]]; then
    export PATH="$source_node_dir/bin:$PATH"
  fi
  if [[ -x "$source_pnpm_dir/bin/pnpm" ]]; then
    export PATH="$source_pnpm_dir/bin:$PATH"
  fi
}

source_rust_path() {
  local home=${CARGO_HOME:-$HOME/.cargo}
  if [[ -x "$source_rust_dir/cargo/bin/rustup" ]]; then
    export CARGO_HOME="$source_rust_dir/cargo" RUSTUP_HOME="$source_rust_dir/rustup"
    export PATH="$CARGO_HOME/bin:$PATH"
  elif [[ -x "$home/bin/cargo" ]]; then
    export PATH="$home/bin:$PATH"
  fi
}

source_activate() {
  case "$1" in rust|desktop|all)
    source_rust_path
    export RUSTUP_TOOLCHAIN="$source_rust_pin"
    ;;
  esac
  case "$1" in node|desktop|all) source_node_path ;; esac
}

source_node_ready() {
  [[ $(node --version 2>/dev/null || true) == "v$source_node_pin" &&
     $(pnpm --version 2>/dev/null || true) == "$source_pnpm_pin" ]]
}

source_rust_ready() {
  rustup run "$source_rust_pin" cargo --version >/dev/null 2>&1 &&
    rustup run "$source_rust_pin" rustc --version >/dev/null 2>&1 || return 1
  if [[ $1 == all ]]; then
    rustup run "$source_rust_pin" rustfmt --version >/dev/null 2>&1 &&
      rustup run "$source_rust_pin" cargo-clippy --version >/dev/null 2>&1 || return 1
  fi
}

source_tools_ready() {
  case "$1" in node|desktop|all) source_node_ready || return 1 ;; esac
  case "$1" in rust|desktop|all) source_rust_ready "$1" || return 1 ;; esac
}

source_dependencies_ready() {
  cmp -s pnpm-lock.yaml node_modules/.pnpm/lock.yaml &&
    node -e 'const fs = require("node:fs"), pkg = require("./package.json");
      if (Object.keys({...pkg.dependencies, ...pkg.devDependencies})
        .some(name => !fs.existsSync("node_modules/" + name))) process.exit(1)'
}

source_require_macos() {
  if [[ "$source_os" != darwin || "$source_arch" == unknown ]]; then
    echo "自动准备源码工具目前支持 Apple Silicon 和 Intel 的 macOS。请先安装 .node-version / package.json / rust-toolchain.toml 指定的工具。" >&2
    return 1
  fi
  if ! xcrun --find clang >/dev/null 2>&1 || ! xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1; then
    echo "需要 macOS 的 Xcode 命令行工具：先运行 xcode-select --install，完成安装后重试。" >&2
    return 1
  fi
}

source_check_download_pins() {
  # A pin change also requires reviewing the official download checksums below.
  if [[ "$source_node_pin" != 24.23.0 || "$source_pnpm_pin" != 10.29.2 || "$source_rustup_pin" != 1.29.3 || -z "$source_rust_pin" ]]; then
    echo "工具版本与下载校验不匹配，请维护者更新脚本中的固定版本。" >&2
    return 1
  fi
}

source_download() {
  local url=$1 expected=$2 file=$3
  if ! curl -q -fsS --proto '=https' --tlsv1.2 --max-redirs 0 --retry 2 --connect-timeout 15 --max-time 600 \
      --speed-time 60 --speed-limit 1024 -o "$file" "$url"; then
    echo "无法下载固定工具，请检查网络后重试：$url" >&2
    return 1
  fi
  # The checksum uses bytes; the macOS Perl shim can fail in an unsupported locale.
  if ! printf '%s  %s\n' "$expected" "$file" | LC_ALL=C shasum -a 256 -c - >/dev/null; then
    echo "官方工具下载校验失败，未安装：$url" >&2
    return 1
  fi
}

source_empty_destination() {
  if [[ -e $1 || -L $1 ]]; then
    echo "工具缓存不可用，未覆盖已有文件：$1" >&2
    return 1
  fi
}

source_provision_node() {
  local stage=$1 sha archive
  if [[ $(node --version 2>/dev/null || true) != "v$source_node_pin" ]]; then
    case "$source_arch" in
      arm64) sha=fceeebf57c1f4f18aa6aa92114e60e3a55fa8a31210fffac52a2886b24a957c6 ;;
      x64) sha=fea7684ed898b204119a840a8283e7062eb61c5a185c1965996d2ebfc36ef666 ;;
    esac
    # macOS Bash 3.2 can treat UTF-8 punctuation as part of a bare variable name.
    echo "准备官方 Node.js ${source_node_pin}（${source_arch}）…"
    source_empty_destination "$source_node_dir"
    archive="node-v$source_node_pin-darwin-$source_arch"
    source_download "https://nodejs.org/dist/v$source_node_pin/$archive.tar.gz" "$sha" "$stage/node.tar.gz"
    tar -xzf "$stage/node.tar.gz" -C "$stage"
    [[ $("$stage/$archive/bin/node" --version) == "v$source_node_pin" ]]
    mv "$stage/$archive" "$source_node_dir"
    source_node_path
  fi
  if [[ $(pnpm --version 2>/dev/null || true) != "$source_pnpm_pin" ]]; then
    echo "准备 pnpm ${source_pnpm_pin}…"
    source_empty_destination "$source_pnpm_dir"
    source_download "https://registry.npmjs.org/pnpm/-/pnpm-$source_pnpm_pin.tgz" \
      8402f675a1f4cc9d4f27bbfab35c2d4a2e1d7eb0131df03dad09619e86674d0c "$stage/pnpm.tgz"
    tar -xzf "$stage/pnpm.tgz" -C "$stage"
    [[ $(node "$stage/package/bin/pnpm.cjs" --version) == "$source_pnpm_pin" ]]
    ln -s pnpm.cjs "$stage/package/bin/pnpm"
    mv "$stage/package" "$source_pnpm_dir"
    source_node_path
  fi
  if ! source_node_ready; then
    echo "无法启用固定 Node 和 pnpm 版本。" >&2
    return 1
  fi
}

source_provision_rust() {
  local stage=$1 scope=$2 sha
  # A missing pin goes into the project tool cache, not into the caller's rustup.
  # When only optional components are missing, install them in the managed copy too.
  export CARGO_HOME="$source_rust_dir/cargo" RUSTUP_HOME="$source_rust_dir/rustup"
  if [[ ! -x "$CARGO_HOME/bin/rustup" ]]; then
    case "$source_rust_arch" in
      aarch64) sha=63752a1919a3a4793173ec70f8f212621a7ce38ba6a246095984482f4de20f9f ;;
      x86_64) sha=bc107f1fb0228de7fa32413c89c1b305cea9cd256e94b01150cd054128145429 ;;
    esac
    echo "准备官方 Rust 工具链管理器…"
    source_download "https://static.rust-lang.org/rustup/archive/$source_rustup_pin/$source_rust_arch-apple-darwin/rustup-init" \
      "$sha" "$stage/rustup-init"
    chmod u+x "$stage/rustup-init"
    "$stage/rustup-init" -y --no-modify-path --default-toolchain none --profile minimal
  fi
  source_rust_path
  local command=(rustup toolchain install "$source_rust_pin" --profile minimal --no-self-update)
  if [[ $scope == all ]]; then command+=(--component rustfmt --component clippy); fi
  echo "准备 Rust ${source_rust_pin}…"
  RUSTUP_DIST_SERVER=https://static.rust-lang.org RUSTUP_UPDATE_ROOT=https://static.rust-lang.org/rustup \
    "${command[@]}"
}

source_lock_preparation() {
  # The OS releases the lock even if a process is interrupted. Never unlink it
  # (waiters must lock the same file). Keep the descriptor open only during setup.
  exec 9>> "$source_tools_cache/.prepare.lock"
  if [[ -x /usr/bin/lockf ]]; then
    /usr/bin/lockf -t 300 9
  else
    flock -w 300 9
  fi
}

source_prepare() {
  local scope=$1 deps=$2
  # The outer pnpm is already running. Disable further package-manager
  # self-selection only in this subprocess, before checking its real version.
  if [[ $scope != rust ]]; then export npm_config_manage_package_manager_versions=false; fi
  source_activate "$scope"
  if source_tools_ready "$scope" && { [[ $deps == tools-only ]] || source_dependencies_ready; }; then return 0; fi
  if [[ -n ${HATECUT_SOURCE_INSTALLING:-} ]]; then
    echo "前端依赖尚未安装完成，安装过程不能再次调用项目启动命令。" >&2
    return 1
  fi
  (
    local previous_umask
    previous_umask=$(umask)
    umask 077
    mkdir -p "$source_tools_cache"
    if ! source_lock_preparation; then
      echo "无法获取源码工具准备锁；若另一条项目命令仍在准备，请等它完成后再试。" >&2
      exit 1
    fi
    # A concurrent first invocation may have already finished while we waited.
    source_activate "$scope"
    if ! source_tools_ready "$scope"; then
      source_require_macos
      source_check_download_pins
      for tool in curl shasum tar; do
        if ! command -v "$tool" >/dev/null; then echo "缺少源码工具准备所需的 ${tool}。" >&2; exit 1; fi
      done
      stage=$(mktemp -d "$source_tools_cache/.download.XXXXXXXX")
      trap 'rm -rf -- "$stage"' EXIT
      trap 'exit 130' INT
      trap 'exit 143' TERM
      case "$scope" in node|desktop|all) source_provision_node "$stage" ;; esac
      case "$scope" in rust|desktop|all)
        if ! source_rust_ready "$scope"; then source_provision_rust "$stage" "$scope"; fi
        ;;
      esac
    fi
    umask "$previous_umask"
    if [[ $deps == dependencies ]] && ! source_dependencies_ready; then
      echo "按 pnpm-lock.yaml 安装项目依赖…"
      HATECUT_SOURCE_INSTALLING="$source_tools_root" pnpm install --frozen-lockfile
    fi
  )
  source_activate "$scope"
  if ! source_tools_ready "$scope"; then
    echo "未能启用项目固定工具链，请检查上面的准备错误。" >&2
    return 1
  fi
  if [[ $deps == dependencies ]] && ! source_dependencies_ready; then
    echo "依赖安装未完成，请检查 pnpm 输出后重试。" >&2
    return 1
  fi
}
