#!/bin/bash
set -euo pipefail
repo=sherlockirene/HateCut-release-check
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_REPOSITORY" == "$repo" && "$GITHUB_REPOSITORY_ID" == 1498260482 ]]
[[ "$GITHUB_REF" == refs/heads/main && "$GITHUB_EVENT_NAME" == workflow_dispatch && "$GITHUB_ACTOR" == sherlockirene ]]
[[ -z "${GH_TOKEN+set}${GITHUB_TOKEN+set}${TAURI_SIGNING_PRIVATE_KEY+set}" ]]
mode="$1"; arch="$2"
[[ "$mode" == discover || "$mode" == update ]]
case "$arch" in
  x64) machine=x86_64; model_arch=x86_64 ;;
  arm64) machine=arm64; model_arch=aarch64 ;;
  *) exit 1 ;;
esac
[[ "$(uname -m)" == "$machine" ]]
umask 077
scratch="$(mktemp -d "$RUNNER_TEMP/hatecut-release-check.XXXXXXXX")"
scratch="$(cd "$scratch" && pwd -P)"
mount="$scratch/mount"
mkdir "$mount" "$scratch/home" "$scratch/tmp"
subpid=
mounted=0
done_clean() {
  if [[ -n "$subpid" ]] && kill -0 "$subpid" 2>/dev/null; then kill "$subpid" 2>/dev/null || true; fi
  if [[ "$mounted" -eq 1 ]]; then hdiutil detach "$mount" >/dev/null || true; fi
  rm -rf -- "$scratch"
}
trap done_clean EXIT
from=0.1.1701; to=0.1.1702
base="https://github.com/$repo/releases/download/v$from"
download() {
  env -i PATH=/usr/bin:/bin HOME="$scratch/home" /usr/bin/curl -q \
    --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --connect-timeout 15 --max-time 130 --max-redirs 5 --retry 3 "$1" -o "$2"
}
file="HateCut-TEST-$from-$arch.dmg"
download "$base/build-$arch.json" "$scratch/manifest.json"
download "$base/$file" "$scratch/$file"
sha="$(jq -er --arg version "$from" --arg arch "$arch" --arg file "$file" \
  'select(.version==$version and .arch==$arch and .identifier=="com.hatecut.releasecheck" and .signing=="ad-hoc" and .dmg==$file) | .sha256 | select(test("^[a-f0-9]{64}$"))' "$scratch/manifest.json")"
[[ -z "${EXPECTED_A_SHA256:-}" || "$sha" == "$EXPECTED_A_SHA256" ]]
printf '%s  %s\n' "$sha" "$scratch/$file" | shasum -a 256 -c - >/dev/null
hdiutil verify "$scratch/$file" >/dev/null
hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$scratch/$file" >/dev/null
mounted=1
bundle="HateCut Release Check.app"
app="$scratch/$bundle"
ditto "$mount/$bundle" "$app"
hdiutil detach "$mount" >/dev/null
mounted=0
plist="$app/Contents/Info.plist"
version() { plutil -extract CFBundleShortVersionString raw -o - "$plist"; }
[[ "$(plutil -extract CFBundleIdentifier raw -o - "$plist")" == com.hatecut.releasecheck ]]
[[ "$(version)" == "$from" ]]
codesign --verify --deep --strict "$app"
bin="$app/Contents/MacOS/podcast-desktop"
[[ "$(lipo -archs "$bin")" == "$machine" ]]
printf '{"mode":"%s","from":"%s","to":"%s"}\n' "$mode" "$from" "$to" > "$scratch/request.json"
env -i PATH=/usr/bin:/bin HOME="$scratch/home" CFFIXED_USER_HOME="$scratch/home" \
  TMPDIR="$scratch/tmp" "$bin" --hatecut-release-check >"$scratch/app.log" 2>&1 &
subpid=$!
a_pid="$subpid"
end=$((SECONDS + 300))
while [[ ! -f "$scratch/result.json" && "$SECONDS" -lt "$end" ]]; do sleep 1; done
if [[ ! -f "$scratch/result.json" ]]; then
  grep -E 'HateCut release check (could not|event)' "$scratch/app.log" || true
  echo "No verified Home/acceptance receipt after 300 seconds ($arch $mode)." >&2
  exit 1
fi
jq -c '{ok,phase,version,arch,code}' "$scratch/result.json"
if [[ "$mode" == discover ]]; then
  jq -e --arg version "$from" --arg arch "$arch" --argjson pid "$a_pid" \
    '.ok and .phase=="discovery" and .version==$version and .arch==$arch and .pid==$pid' "$scratch/result.json" >/dev/null
  jq -e --arg arch "$model_arch" '.ok and .component=="vad" and .downloaded and (.activated|not) and .arch==$arch and .version=="6.0.0" and .bytes==1245151 and .sha256=="4cbf549b8326f60f80f2536d9eefeb450a9abe83365a098031c89719f1be17d2"' \
    "$scratch/component.json"
  [[ "$(version)" == "$from" ]]
else
  jq -e --arg from "$from" --arg to "$to" --arg arch "$arch" \
    '.ok and .phase=="verified_before_install" and .from==$from and .to==$to and .arch==$arch and (.projectSha256|test("^[a-f0-9]{64}$"))' "$scratch/before-install.json"
  jq -e --arg version "$to" --arg arch "$arch" --argjson pid "$a_pid" \
    '.ok and .phase=="restart" and .version==$version and .arch==$arch and .pid!=$pid' "$scratch/result.json" >/dev/null
  [[ "$(version)" == "$to" ]]
  codesign --verify --deep --strict "$app"
  [[ "$(lipo -archs "$bin")" == "$machine" ]]
  test -s "$scratch/acceptance.podedit"
fi
printf 'Verified anonymous packaged app: %s %s\n' "$arch" "$mode"
