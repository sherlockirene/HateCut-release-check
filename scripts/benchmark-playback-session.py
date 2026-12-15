#!/usr/bin/env python3
"""Exercise the real default audio device using a local, disposable project."""
import argparse
import json
import math
from pathlib import Path
import subprocess
import tempfile
import time


def playback_seeks(run, folder, fixture, repetitions):
    asset = run("asset", "add", "--input", fixture)
    media = asset["media"]
    duration = media["durationUs"]
    if not duration or duration < 4_000_000:
        raise ValueError("The seek fixture must be at least four seconds long")
    positions = [1_000_000, duration // 2 + 1_000_000, duration - 1_000_000]
    for index, position in enumerate(positions):
        run("wave", "preview", "--asset", asset["id"], "--base-revision", 0,
            "--start-us", position, "--end-us", position + 300_000,
            "--output", folder / f"warm-{index}.wav")
    requests = [{"revision": 0, "startUs": position, "endUs": position + 300_000}
                for _ in range(repetitions) for position in positions]
    request_file = folder / "seeks.json"
    request_file.write_text(json.dumps(requests), encoding="utf-8")
    samples = run("wave", "play-series", "--asset", asset["id"], "--input", request_file)
    session = samples[0]["deviceSession"]
    assert session is not None and not samples[0]["deviceReused"]
    assert all(sample["deviceSession"] == session and sample["deviceReused"] for sample in samples[1:])
    assert all(sample["underruns"] == 0 for sample in samples)
    warm = sorted(sample["firstBufferUs"] for sample in samples[1:])
    print(json.dumps({
        "fixtureDurationUs": duration, "fixtureTracks": len(media["tracks"]),
        "deviceRate": samples[0]["deviceRate"], "deviceSession": session,
        "firstOpenUs": samples[0]["firstBufferUs"], "warmSampleCount": len(warm),
        "warmP95Us": warm[math.ceil(len(warm) * .95) - 1], "warmMaxUs": warm[-1],
        "warmUsInOrder": [sample["firstBufferUs"] for sample in samples[1:]],
    }), flush=True)


def playback_stress(run, folder, seconds, cuts):
    deleted_us = 20_000
    source_seconds = seconds + cuts * deleted_us / 1_000_000
    fixture = folder / "silence-three-tracks.mkv"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error",
        "-f", "lavfi", "-i", f"anullsrc=r=48000:cl=stereo:d={source_seconds}",
        "-f", "lavfi", "-i", f"anullsrc=r=48000:cl=mono:d={source_seconds}",
        "-map", "0:a", "-map", "1:a", "-map", "1:a", "-metadata:s:a:0", "title=mix",
        "-c:a", "flac", "-compression_level", "0", "-frame_size", "480", str(fixture),
    ], check=True)
    asset = run("asset", "add", "--input", fixture)["id"]
    spacing = seconds * 1_000_000 // (cuts + 1)
    operations = [{"op": "wave_delete", "assetId": asset,
                   "startUs": number * spacing, "endUs": number * spacing + deleted_us}
                  for number in range(cuts, 0, -1)]
    intent = folder / "cuts.json"
    intent.write_text(json.dumps({"baseRevision": 0, "title": "Synthetic playback stress",
                                  "operations": operations}), encoding="utf-8")
    run("intent", "submit", "--input", intent)
    run("intent", "approve", "--intent", 1)
    run("edit", "apply", "--intent", 1)
    run("wave", "prepare", "--asset", asset)
    project = run("wave", "read", "--asset", asset)
    assert len(project["kept"]) == cuts + 1 and project["sampleCount"] == seconds * 48_000, project
    print(json.dumps({"phase": "playing", "seconds": seconds, "cuts": cuts}), flush=True)
    start = time.monotonic()
    result = run("wave", "play", "--asset", asset, "--base-revision", project["revision"],
                 "--start-us", 0, "--end-us", seconds * 1_000_000)
    assert result["phase"] == "finished" and result["positionUs"] == seconds * 1_000_000, result
    assert result["underruns"] == 0, result
    print(json.dumps({"seconds": seconds, "cuts": cuts, "wallSeconds": time.monotonic() - start,
                      "status": result}), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--fixture", type=Path, help="Use an existing synthetic audio fixture for repeated seeks")
    parser.add_argument("--repetitions", type=int, default=10)
    parser.add_argument("--seconds", type=int, default=1800, help="Continuous duration when no seek fixture is supplied")
    parser.add_argument("--cuts", type=int, default=300)
    args = parser.parse_args()
    if args.repetitions < 2 or args.cuts < 1 or args.seconds * 50 <= args.cuts + 1:
        parser.error("Provide at least two seek repetitions and leave more than 20 ms between cuts")
    binary = args.cli.resolve()
    with tempfile.TemporaryDirectory(prefix="podcast-device-benchmark-") as temp:
        folder = Path(temp)
        def run(*values):
            outcome = subprocess.run([str(binary), "--project", str(folder / "project.sqlite"),
                                      *map(str, values)], capture_output=True, text=True)
            data = json.loads(outcome.stdout)
            if not data["ok"]:
                raise RuntimeError(data["error"])
            return data["result"]
        run("project", "create")
        if args.fixture:
            playback_seeks(run, folder, args.fixture.resolve(), args.repetitions)
        else:
            playback_stress(run, folder, args.seconds, args.cuts)


if __name__ == "__main__":
    main()
