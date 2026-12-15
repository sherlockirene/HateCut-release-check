#!/usr/bin/env python3
"""Repeatable CLI render baseline. Timings end at WAV creation, before device playback."""
import argparse
import json
import math
import pathlib
import subprocess
import tempfile
import time


def run_cli(binary, project, *args):
    result = subprocess.run(
        [str(binary), "--project", str(project), *map(str, args)],
        capture_output=True,
        check=False,
    )
    data = json.loads(result.stdout)
    if not data["ok"]:
        raise RuntimeError(data["error"])
    return data["result"]


def create_fixture(path, seconds):
    # 10 ms packets keep Matroska's millisecond PTS exact. Distinct periodic
    # markers and a delayed guest let future checks measure synchronization.
    marker = "if(lt(mod(t,60),0.02),"
    host = f"{marker}0.1,0)"
    guest = f"{marker}0.2,0)"
    mix = f"{host}+{guest.replace('mod(t,60)', 'mod(t+59.93,60)')}"
    period = min(seconds, 60)
    filters = (
        f"aevalsrc='{mix}|{mix}':s=48000:d={period}[mix];"
        f"aevalsrc='{host}':s=48000:d={period}[host];"
        f"aevalsrc='{guest}':s=48000:d={period - 0.07},asetpts=PTS+0.07/TB[guest]"
    )
    repeated = period < seconds
    seed = path.with_name("period.mkv") if repeated else path
    subprocess.run(
        [
            "ffmpeg", "-nostdin", "-v", "error", "-filter_complex", filters,
            "-map", "[mix]", "-map", "[host]", "-map", "[guest]",
            "-metadata:s:a:0", "title=mix", "-metadata:s:a:1", "title=主持人",
            "-metadata:s:a:2", "title=嘉宾", "-c:a", "flac", "-compression_level", "0",
            "-frame_size", "480", "-threads", "1", "-output_ts_offset", "0" if repeated else "2",
            str(seed),
        ],
        check=True,
    )
    if repeated:
        subprocess.run([
            "ffmpeg", "-nostdin", "-v", "error", "-stream_loop", "-1", "-i", str(seed),
            "-t", str(seconds), "-map", "0:a", "-c", "copy", "-output_ts_offset", "2", str(path),
        ], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=pathlib.Path, required=True)
    parser.add_argument("--fixture", type=pathlib.Path, required=True,
                        help="Existing fixture, or destination for a new synthetic MKV")
    parser.add_argument("--seconds", type=int, default=18000,
                        help="Duration when generating a new fixture (default: five hours)")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--prepare", action="store_true",
                        help="Prepare the full primary PCM cache before timing the seeks")
    args = parser.parse_args()
    if args.seconds < 4 or args.runs < 1:
        parser.error("--seconds must be at least 4 and --runs must be positive")
    fixture = args.fixture.resolve()
    if not fixture.exists():
        # Never leave an interrupted encode at the path used on the next run.
        with tempfile.TemporaryDirectory(dir=fixture.parent) as staging:
            new_fixture = pathlib.Path(staging) / "fixture.mkv"
            create_fixture(new_fixture, args.seconds)
            new_fixture.rename(fixture)

    with tempfile.TemporaryDirectory(prefix="podcast-seek-") as scratch:
        folder = pathlib.Path(scratch)
        project = folder / "project.sqlite"

        def command(*values):
            return run_cli(args.cli.resolve(), project, *values)

        command("project", "create")
        asset = command("asset", "add", "--input", fixture)
        media = asset["media"]
        duration = media["durationUs"]
        if len(media["tracks"]) != 3 or duration != args.seconds * 1_000_000:
            raise SystemExit(f"fixture is not the expected three-track {args.seconds}s file: {media}")
        revision = command("wave", "read", "--asset", asset["id"])["revision"]
        preparation = None
        if args.prepare:
            t0 = time.perf_counter()
            prepared = command("wave", "prepare", "--asset", asset["id"])
            preparation = {"wallMs": round((time.perf_counter() - t0) * 1000, 1), **prepared}
        metrics = {}
        for name, start in [("start", 0), ("middle", duration // 2), ("end", duration - 1_000_000)]:
            times = []
            for attempt in range(args.runs):
                path = folder / f"{name}-{attempt}.wav"
                t0 = time.perf_counter()
                command("wave", "preview", "--asset", asset["id"], "--base-revision", revision,
                        "--start-us", start, "--end-us", start + 1_000_000, "--output", path)
                times.append(round((time.perf_counter() - t0) * 1000, 1))
            metrics[name] = {"positionUs": start, "runsMs": times}
            if len(times) >= 5:
                metrics[name]["p95Ms"] = sorted(times)[math.ceil(len(times) * 0.95) - 1]
        print(json.dumps({
            "fixtureBytes": fixture.stat().st_size, "durationUs": duration, "windowUs": 1_000_000,
            "containerStartUs": media["startUs"],
            "streams": [
                {"index": track["streamIndex"], "channels": track["channels"], "startUs": track["startUs"]}
                for track in media["tracks"]
            ],
            "metric": "cli_to_wav_ms", "osFileCache": "uncontrolled",
            "cachePreparation": preparation, "positions": metrics,
        }, indent=2))


if __name__ == "__main__":
    main()
