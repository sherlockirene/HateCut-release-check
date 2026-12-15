#!/bin/bash
set -euo pipefail
repo=sherlockirene/HateCut-release-check
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_REPOSITORY" == "$repo" && "$GITHUB_REPOSITORY_ID" == 1498260482 ]]
[[ "$GITHUB_REF" == refs/heads/main && "$GITHUB_EVENT_NAME" == workflow_dispatch && "$GITHUB_ACTOR" == sherlockirene ]]
[[ "$GITHUB_WORKFLOW_REF" == "$repo/.github/workflows/intel-release-check.yml@refs/heads/main" ]]
[[ "$GITHUB_SHA" =~ ^[a-f0-9]{40}$ && -n "$GH_TOKEN" && -z "${TAURI_SIGNING_PRIVATE_KEY+set}" ]]
version="$1"
source="$2"
[[ "$version" == 0.1.1701 || "$version" == 0.1.1702 ]]
publish() {
  tag="$1"; shift
  if gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then
    echo "Refusing to overwrite existing $tag" >&2
    return 1
  fi
  gh release create "$tag" --repo "$repo" --target "$GITHUB_SHA" --latest=false "$@"
}
if [[ "$version" == 0.1.1701 ]]; then
  model_tmp="$(mktemp -d)"
  trap 'rm -rf -- "$model_tmp"' EXIT
  for arch in arm64 x64; do
    tag=v0.1.9-beta.1
    [[ "$arch" == x64 ]] || tag=v0.1.8-beta.1
    catalog="scripts/release-check/$arch"
    base64 --decode "$catalog/vad-signature.base64" > "$model_tmp/vad.json.sig"
    openssl dgst -sha256 -verify scripts/release-check/components.pem \
      -signature "$model_tmp/vad.json.sig" "$catalog/vad.json"
    publish "$tag" --prerelease --title "TEST ONLY: Silero catalogue ($arch)" \
      --notes "Signed catalogue for the isolated release check. Weight is downloaded by the app from pinned faster-whisper v1.2.1, not uploaded in this repository." \
      "$catalog/vad.json" "$model_tmp/vad.json.sig" scripts/release-check/*-MIT.txt
  done
fi
cd "$source"
for arch in x64 arm64; do
  [[ -f "HateCut-TEST-$version-$arch.dmg" && -f "podcast-update-$version-$arch.zip" && -f "build-$arch.json" ]]
  jq -e --arg sha "$GITHUB_SHA" --arg version "$version" --arg arch "$arch" \
    '.sourceSha==$sha and .version==$version and .arch==$arch and .releaseCheck and .signing=="ad-hoc"' "build-$arch.json" >/dev/null
  dm="HateCut-TEST-$version-$arch.dmg"
  printf '%s  %s\n' "$(jq -r .sha256 "build-$arch.json")" "$dm" | sha256sum -c -
done
[[ "$(find . -maxdepth 1 -type f | wc -l)" -eq 8 && -z "$(find . -type l)" ]]
sha256sum -- * > SHA256SUMS
# Non-prerelease is intentional: the normal production updater ignores GitHub prereleases.
publish "v$version" --title "TEST ONLY: isolated x64 + arm64 release $version" \
  --notes 'Verification fixture, not the HateCut release. macOS ad-hoc signatures only, not notarized. It uses its own app ID, updater trust, and data store. Complete ASR/alignment/punctuation models are not included. The FFmpeg 8.1.4 corresponding source and build recipe accompany the binaries.' \
  -- *
