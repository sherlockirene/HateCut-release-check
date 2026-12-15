#!/bin/bash
set -eo pipefail

if [[ ${1:-} != run ]]; then exec cargo "$@"; fi
shift
build_args=()
lock=(--locked)
for arg in "$@"; do
  [[ $arg != -- ]] || break
  case "$arg" in --locked|--frozen) lock=() ;; esac
  build_args+=("$arg")
done

# Reuse Cargo's normal cache and Tauri's exact build options. Arguments
# after -- belong to the desktop app, not the CLI build.
cargo build "${lock[@]}" --bin podcastctl "${build_args[@]}"
exec cargo run "${lock[@]}" "$@"
