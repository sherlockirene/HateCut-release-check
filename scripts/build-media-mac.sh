#!/bin/bash
set -euf
export LC_ALL=en_US.UTF-8
version=8.1.4
archive=ffmpeg-$version.tar.xz
expected=8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac
root="$HOME/Library/Caches/podcast-desktop/media"
key=$(shasum -a 256 "$0" | cut -d' ' -f1)
mode=${1:-base}
dest="$root/$(uname -m)-$key-$mode"
mkdir -p "$root"
if [ ! -d "$dest" ]; then
  work=$(mktemp -d "$root/build.XXXXXX")
  trap 'rm -rf "$work"' EXIT
  (
    cd "$work"
    curl -fsSL --retry 3 "https://ffmpeg.org/releases/$archive" -o "$archive"
    echo "$expected  $archive" | shasum -a 256 -c -
    tar xf "$archive"
    mkdir result
    mv "$archive" result/
    cd "ffmpeg-$version"
    if [ "$(uname -m)" = x86_64 ]; then
      curl -fsSL --retry 3 https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/macosx/nasm-2.16.03-macosx.zip -o nasm.zip
      echo "0d29bcd8a5fc617333f4549c7c1f93d1866a4a0915c40359e0a8585bb1a5aa75  nasm.zip" | shasum -a 256 -c -
      unzip -q nasm.zip nasm-2.16.03/nasm
      export PATH="$PWD/nasm-2.16.03:$PATH"
    fi
    export MACOSX_DEPLOYMENT_TARGET=11.0
    if [ "$mode" = full ]; then
      ./configure --disable-autodetect --disable-network --disable-doc --disable-debug --enable-zlib
    else
      ./configure --disable-everything --disable-autodetect --disable-network --disable-doc --disable-debug --disable-avdevice --disable-swscale --enable-zlib --enable-protocol=file,pipe --enable-demuxer=matroska,mov,wav,mp3,aac,flac,ogg,aiff,pcm_f32le --enable-decoder=aac,aac_latm,alac,ac3,eac3,mp3,mp3float,mp2,opus,vorbis,flac,pcm_* --enable-parser=aac,aac_latm,ac3,mpegaudio,opus,vorbis,flac --enable-filter=aresample,atrim,asetpts,apad,asettb,aformat,abuffer,abuffersink,anull --enable-encoder=pcm_f32le,pcm_s16le --enable-muxer=wav,pcm_s16le,pcm_f32le
    fi
    make -j6 ffmpeg ffprobe
    for tool in ffmpeg ffprobe; do
      if otool -L "$tool" | grep -q '^[[:space:]]*libz.1.dylib '; then
        install_name_tool -change libz.1.dylib /usr/lib/libz.1.dylib "$tool"
      fi
    done
    cp ffmpeg ffprobe COPYING.LGPLv2.1 LICENSE.md ../result/
    mv ../result "$dest"
  ) >&2
fi
echo "$dest"
