#!/bin/bash
# Check both contributor builds against the same core and synthetic CLI tests.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/source-tools.sh
source_node_path
source_rust_path
if [[ $# -gt 1 || (${1:-} != "" && ${1:-} != --cached) ]]; then
  echo "Usage: bash scripts/test-contributor.sh [--cached]" >&2
  exit 2
fi
for tool in rustup node ffmpeg ffprobe sandbox-exec; do
  command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done
read -r node_version < .node-version
node_major=${node_version%%.*}
[[ $(node -p 'process.versions.node.split(".")[0]') == "$node_major" ]] || {
  echo "Use Node $node_major from .node-version (found $(node --version))." >&2
  exit 1
}
[[ -f dist/index.html ]] || { echo "Run pnpm run build before this check." >&2; exit 1; }

# Resolve rust-toolchain.toml before isolating HOME, the registry and target.
host=$(rustc --print host-tuple)
cargo=$(rustup which cargo)
# Nested pnpm commands still need the already-selected toolchain in an empty HOME.
rustup_home=$(rustup show home)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/hatecut-check.XXXXXXXX")
# macOS runner TMPDIR can begin with the /var symlink. Keep the
# installed test executable on a physical path; do not bypass updater checks.
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/home"
target="$tmp/target"
if [[ ${1:-} == --cached ]]; then
  # Reuse only an explicitly selected build cache. Runtime HOME is still empty.
  target=${CARGO_TARGET_DIR:-$target}
fi
# The isolated Intel toolchain cannot locate the optional objcopy dylib.
# Suppress debug info at emission, but do not post-process test binaries.
clean=(/usr/bin/env -i HOME="$tmp/home" TMPDIR="$tmp" PATH="${cargo%/*}:$PATH"
  RUSTUP_HOME="$rustup_home"
  CARGO_TARGET_DIR="$target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
  CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_STRIP=none CARGO_PROFILE_TEST_STRIP=none
  CARGO_BUILD_JOBS=4 GIT_TERMINAL_PROMPT=0)
if [[ ${1:-} == --cached ]]; then
  clean+=(CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" CARGO_CACHE_AUTO_CLEAN_FREQUENCY=never)
fi
manifest=(--locked --manifest-path src-tauri/Cargo.toml)
if [[ ${1:-} != --cached ]]; then
  "${clean[@]}" cargo fetch "${manifest[@]}" --target "$host"
fi

# Cargo's --offline alone doesn't keep build scripts or the CLI offline.
# Allow only local mock update responses; never run GitHub's local helper.
profile='(version 1) (allow default)
(deny network-outbound (remote ip "*:*"))
(allow network-outbound (remote ip "localhost:*"))
(deny process-exec (regex #"/gh$"))'
offline=("${clean[@]}" /usr/bin/sandbox-exec -p "$profile" cargo --offline)
"${offline[@]}" clippy "${manifest[@]}" --all-targets -- -D warnings
"${offline[@]}" test "${manifest[@]}" --lib --tests -- --test-threads=3 | tee "$tmp/result"
# An exact real-CLI edit scenario previously guarded this contributor check.
# Verify it still ran even as other integration tests are added or regrouped.
grep -Eq '^test help_examples_round_trip_through_a_complete_local_edit \.\.\. ok$' "$tmp/result"

# Check supported modes individually. Preview is an ARM diagnostic mode, not
# a requirement on Intel. These are compile checks, not packaging or benchmarks.
"${offline[@]}" check "${manifest[@]}" --all-targets --features startup-diagnostics
"${offline[@]}" test "${manifest[@]}" --lib --features startup-diagnostics \
  startup::order::tests -- --test-threads=3 | tee "$tmp/startup-result"
grep -Eq '^test startup::order::tests::real_tauri_builder_on_mock_runtime_queues_open_until_window_is_present \.\.\. ok$' "$tmp/startup-result"
"${offline[@]}" check "${manifest[@]}" --all-targets --features editor-test-timing
features=tauri/custom-protocol
if [[ "$host" == aarch64-apple-darwin ]]; then
  features=speech-perf-preview,$features
fi
"${offline[@]}" check "${manifest[@]}" --all-targets --features "$features"
echo "Rust checks passed ($host); synthetic CLI edit covered, no release build."
