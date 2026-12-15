"""Sign only verified, unsigned preview archives from this workflow run."""
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import zipfile

REPO = "sherlockirene/HateCut-release-check"
CLI = "https://registry.npmjs.org/@tauri-apps/cli-linux-x64-gnu/-/cli-linux-x64-gnu-2.13.0.tgz"
INTEGRITY = "Riq+64bPGAFoLjgnqcslFIb0Rijnm5oCjLCX6xZETWClNPMADmHflCyNwLO7XO3s97Uv6ZX2yTnpwULAyII08A=="
RUN = 'require(process.argv[1]).run(process.argv.slice(2),"tauri",err=>{if(err)process.exit(1)})'
ROOT = Path(__file__).resolve().parent
VERSIONS = ["0.1.1701", "0.1.1702"]
ARCHES = ["x64", "arm64"]  # Deposit FFmpeg corresponding source before comparing the other build.


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def setup(path):
    archive = subprocess.check_output(["curl", "-q", "--proto", "=https", "-fSs",
        "--retry", "2", "--max-time", "45", CLI])
    require(hashlib.sha512(archive).digest() == base64.b64decode(INTEGRITY),
            "signer npm integrity mismatch")
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as tf:
        entry = tf.getmember("package/cli.linux-x64-gnu.node")
        require(entry.isfile() and 0 < entry.size <= 64 * 1024**2, "missing pinned signer")
        path.write_bytes(tf.extractfile(entry).read())


def sign(cli, parent, version, arch):
    dmg = f"HateCut-TEST-{version}-{arch}.dmg"
    payload = f"{arch}.app.tar.gz"
    expected = [dmg, payload, "checksums.txt", "manifest.json",
                "ffmpeg-8.1.4.tar.xz", "build-media-mac.sh"]
    require(sorted(x.name for x in parent.iterdir()) == sorted(expected)
            and all(x.is_file() and not x.is_symlink() for x in parent.iterdir()), "unexpected artifact files")
    m = json.loads((parent/"manifest.json").read_text())
    require(m["version"] == version and m["arch"] == arch and m["dmg"] == dmg
            and m["identifier"] == "com.hatecut.releasecheck" and m["releaseCheck"]
            and m["sourceSha"] == os.environ["GITHUB_SHA"] and m["signing"] == "ad-hoc",
            "manifest does not describe the reviewed source build")
    require(m["sha256"] == hashlib.file_digest((parent/dmg).open("rb"), "sha256").hexdigest(),
            "DMG hash mismatch")
    archive = parent/payload
    require(0 < archive.stat().st_size < 2**28, "unexpected update payload size")
    command = ["node", "-e", RUN, str(cli), "signer", "sign", "--app-version", version, payload]
    proc = subprocess.run(command, cwd=parent, timeout=90,
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        env={"PATH": os.environ["PATH"], "CI":"true", "HOME": str(cli.parent),
             "TAURI_SIGNING_PRIVATE_KEY": os.environ["TAURI_SIGNING_PRIVATE_KEY"],
             "TAURI_SIGNING_PRIVATE_KEY_PASSWORD": ""})
    require(proc.returncode == 0, "Tauri could not sign the reviewed archive")
    sig = archive.with_suffix(".gz.sig")
    require(0 < sig.stat().st_size < 8192, "invalid signature size")
    subprocess.run(["node", str(ROOT/"verify-update.mjs"), version, arch, str(archive), str(sig)],
        check=True, env={"PATH": os.environ["PATH"]}, timeout=60)
    dest = parent/f"podcast-update-{version}-{arch}.zip"
    with zipfile.ZipFile(dest, "x", compression=zipfile.ZIP_STORED) as z:
        z.write(archive, f"update-{arch}/{payload}")
        z.write(sig, f"update-{arch}/{payload}.sig")
    return [dmg, dest.name]


def main():
    require(os.environ.get("GITHUB_REPOSITORY") == REPO and os.environ.get("GITHUB_REPOSITORY_ID") == "1498260482"
            and os.environ.get("GITHUB_ACTIONS") == "true" and os.environ.get("GITHUB_EVENT_NAME") == "workflow_dispatch"
            and os.environ.get("GITHUB_REF") == "refs/heads/main" and os.environ.get("GITHUB_ACTOR") == "sherlockirene"
            and os.environ.get("GITHUB_WORKFLOW_REF") == REPO+"/.github/workflows/intel-release-check.yml@refs/heads/main"
            and re.fullmatch("[0-9a-f]{40}", os.environ.get("GITHUB_SHA", "")), "untrusted signing context")
    base, path = map(Path, sys.argv[2:])
    if sys.argv[1] == "prepare":
        require(not os.environ.get("TAURI_SIGNING_PRIVATE_KEY"), "secret supplied to download step")
        setup(path)
        return
    require(sys.argv[1] == "sign" and path.is_file() and not path.is_symlink()
            and "GH_TOKEN" not in os.environ and os.environ.get("TAURI_SIGNING_PRIVATE_KEY"), "invalid signer context")
    for version in VERSIONS:
        dest = base/f"signed-{version}"
        dest.mkdir()
        for arch in ARCHES:
            parent = base/f"unsigned-{version}-{arch}"
            relevant = sign(path, parent, version, arch)
            for name in relevant:
                (parent/name).rename(dest/name)
            (parent/"manifest.json").rename(dest/f"build-{arch}.json")
            if arch == "x64":
                for name in ["ffmpeg-8.1.4.tar.xz", "build-media-mac.sh"]:
                    (parent/name).rename(dest/name)
            else:
                for name in ["ffmpeg-8.1.4.tar.xz", "build-media-mac.sh"]:
                    require(hashlib.file_digest((parent/name).open("rb"), "sha256").digest() ==
                            hashlib.file_digest((dest/name).open("rb"), "sha256").digest(),
                            "media corresponding source mismatch")


if __name__ == "__main__":
    main()
