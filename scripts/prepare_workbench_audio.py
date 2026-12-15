"""Prepare local-only Storybook tracks from the five-minute MKV and SRT."""

import argparse
import json
from pathlib import Path
import shutil
import struct
import subprocess


def capture(*args: str) -> bytes:
    return subprocess.check_output(args)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("media", type=Path)
    parser.add_argument("subtitle", type=Path)
    parser.add_argument("output", type=Path)
    options = parser.parse_args()
    options.output.mkdir(parents=True, exist_ok=True)
    streams = json.loads(capture(
        "ffprobe", "-v", "error", "-select_streams", "a", "-show_entries",
        "stream=index,start_time:stream_tags=title:format=duration,start_time",
        "-of", "json", str(options.media),
    ))
    if not streams["streams"]:
        parser.error("素材没有音轨")
    length = float(streams["format"]["duration"])
    base = float(streams["format"].get("start_time", "0"))
    tracks = []
    for stream in streams["streams"]:
        index = stream["index"]
        title = stream.get("tags", {}).get("title") or f"音轨 {index}"
        audio = options.output / f"track-{index}.mp3"
        command = ["ffmpeg", "-nostdin", "-loglevel", "error", "-i", str(options.media),
                   "-map", f"0:{index}", "-ac", "1"]
        filters = "aresample=24000:async=1:first_pts=0,apad"
        subprocess.run([*command, "-af", filters, "-t", str(length), "-b:a", "48k", "-y", str(audio)], check=True)
        signal = capture(*command, "-af", "aresample=4000:async=1:first_pts=0,apad",
                         "-t", str(length), "-f", "s16le", "pipe:1")
        samples = len(signal) // 2
        bins = [0] * 960
        for at, (value,) in enumerate(struct.iter_unpack("<h", signal)):
            bucket = at * len(bins) // samples
            bins[bucket] = max(bins[bucket], abs(value))
        tracks.append({
            "streamIndex": index, "title": title,
            "startUs": round((float(stream.get("start_time", base)) - base) * 1_000_000),
            "durationUs": None, "audio": audio.name,
            "peaks": [round(value / 32768, 4) for value in bins],
        })
    (options.output / "fixture.json").write_text(json.dumps({
        "name": options.media.stem, "duration": length, "tracks": tracks,
        "primary": next((track["streamIndex"] for track in tracks if track["title"] == "合并"), tracks[0]["streamIndex"])
    }, ensure_ascii=False), encoding="utf-8")
    shutil.copyfile(options.subtitle, options.output / "source.srt")


if __name__ == "__main__":
    main()
