#!/usr/bin/env python3
"""Exercise playback, SQLite writes and cold waveform work in separate processes."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import math
import shutil
from pathlib import Path
import subprocess
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--seconds", type=int, default=15)
    parser.add_argument("--repetitions", type=int, default=8)
    parser.add_argument("--cold", action="store_true", help="Begin playback without explicitly preparing the main track")
    parser.add_argument("--live-seeks", action="store_true", help="Also seek while a separate process is committing edits")
    parser.add_argument("--soak", action="store_true", help="Seed 300 cuts and keep submitting small batches during playback")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="podcast-concurrent-") as temp:
        folder = Path(temp)
        database = folder / "project.sqlite"

        def execute(*args, expected=None):
            completed = subprocess.run(
                [str(cli), "--project", str(database), *map(str, args)],
                check=False, capture_output=True, text=True,
            )
            response = json.loads(completed.stdout)
            if expected:
                assert response["error"]["code"] == expected, response
                return response["error"]
            assert response["ok"], response
            return response["result"]

        cli = args.cli.resolve()
        execute("project", "create")
        media = execute("asset", "add", "--input", args.fixture.resolve())
        asset = media["id"]
        duration = media["media"]["durationUs"]
        positions = [1_000_000, duration // 2 + 1_000_000, duration - 1_000_000]
        assert args.seconds * 1_000_000 + 40_000_000 < duration
        limit = args.seconds * 1_000_000 + 1_000_000
        run_start = time.monotonic()
        revision = 0
        removed = 0
        next_intent = 1

        def apply_batch(operations):
            nonlocal revision, removed, next_intent
            intent = folder / "batch.json"
            intent.write_text(json.dumps(dict(baseRevision=revision, title="AI batch fixture", operations=operations)))
            execute("intent", "submit", "--input", intent)
            execute("intent", "approve", "--intent", next_intent)
            start = time.monotonic()
            execute("edit", "apply", "--intent", next_intent)
            elapsed = round((time.monotonic() - start) * 1000, 1)
            removed += sum(edit["endUs"] - edit["startUs"] for edit in operations)
            next_intent += 1
            revision += 1
            return elapsed

        if args.soak:
            spacing = args.seconds * 1_000_000 // 302
            apply_batch([
                dict(op="wave_delete", assetId=asset, startUs=i * spacing, endUs=i * spacing + 20000)
                for i in range(300, 0, -1)
            ])
        playing_revision = revision

        with ThreadPoolExecutor(max_workers=4) as workers:
            if not args.cold:
                # Populate only the playing track, leaving cold waveform work to compete.
                execute("wave", "prepare", "--asset", asset)
            def waveform(stream):
                start = time.monotonic()
                execute("track", "waveform", "--asset", asset, "--stream", stream)
                return {"stream": stream, "wallMs": round((time.monotonic() - start) * 1000)}

            background = [workers.submit(waveform, track["streamIndex"])
                          for track in media["media"]["tracks"]]
            play = workers.submit(execute, "wave", "play", "--asset", asset,
                                  "--base-revision", playing_revision, "--start-us", 1_000_000, "--end-us", limit)
            playback_started = time.monotonic()
            if args.soak:
                print(json.dumps({"phase":"playing", "seconds":args.seconds, "cuts":300}), flush=True)
            time.sleep(1)
            assert not play.done(), "playback did not overlap edits"
            operations = [
                dict(op="wave_delete", assetId=asset, startUs=100_000 + i * 40_000,
                     endUs=110_000 + i * 40_000)
                for i in range(1000, 0, -1)
            ]
            batch_ms = apply_batch(operations)

            # A client holding the original version must refresh before editing.
            edit_args = ["wave", "delete", "--asset", asset, "--start-us", 1_000_000, "--end-us", 1_020_000]
            execute(*edit_args, "--base-revision", playing_revision, expected="VERSION_CONFLICT")
            start = time.monotonic()
            execute(*edit_args, "--base-revision", revision)
            revision += 1
            removed += 20000
            human_ms = round((time.monotonic() - start) * 1000, 1)
            assert not play.done(), "edit and playback did not overlap"
            small_batches_ms = []
            if args.soak:
                for fraction in (0.1, 0.25, 0.5, 0.75, 0.9):
                    while (remaining := playback_started + fraction * args.seconds - time.monotonic()) > 0:
                        time.sleep(min(5, remaining))
                    assert not play.done(), "playback ended before scheduled batch"
                    small_batches_ms.append(apply_batch([
                        dict(op="wave_delete", assetId=asset, startUs=i * 250_000,
                             endUs=i * 250_000 + 10000)
                        for i in range(200, 0, -1)
                    ]))
            active = play.result()
            assert active["positionUs"] == limit and active["revision"] == playing_revision, active

            # Keep waveform work active during the warm seek pass by requesting peaks
            # from another registered source path with an independent cache identity.
            secondary = folder / "waveform-competitor.mkv"
            shutil.copyfile(args.fixture.resolve(), secondary)
            other = execute("asset", "add", "--input", secondary)
            def competing_waveform(stream):
                start = time.monotonic()
                execute("track", "waveform", "--asset", other["id"], "--stream", stream)
                return {"stream": stream, "wallMs": round((time.monotonic() - start) * 1000)}
            seek_bg = [workers.submit(competing_waveform, tr["streamIndex"])
                       for tr in other["media"]["tracks"]]
            requests = folder / "seeks.json"
            requests.write_text(json.dumps([
                dict(revision=revision, startUs=position, endUs=position + 200_000)
                for _ in range(args.repetitions) for position in [positions[0], positions[1], positions[2] - removed]
            ]))
            samples = execute("wave", "play-series", "--asset", asset, "--input", requests)
            overlapped = sum(not job.done() for job in seek_bg)
            latency_us = sorted(sample["firstBufferUs"] for sample in samples[1:])
            print(json.dumps({
                "batchMs": batch_ms, "foregroundEditMs": human_ms, "staleConflict": True,
                "smallBatchesMs": small_batches_ms, "initialCuts": 300 if args.soak else 0,
                "continuous": active, "coldStart": args.cold, "waveforms": [job.result() for job in background],
                "seekP95Us": latency_us[math.ceil(len(latency_us) * .95) - 1],
                "seekSamples": len(latency_us), "overlappingWaveformsAtEndOfSeeks": overlapped,
                "seekUnderruns": sum(sample["underruns"] for sample in samples),
                "totalWallMs": round((time.monotonic() - run_start) * 1000),
            }), flush=True)
            if args.live_seeks:
                requests.write_text(json.dumps([
                    dict(revision=revision, startUs=position, endUs=position + 50_000)
                    for _ in range(30) for position in [2_000_000, positions[1], positions[2] - removed - 5_000_000]
                ]))
                moving = workers.submit(execute, "wave", "play-series", "--asset", asset, "--input", requests, "--follow-latest")
                concurrent_writes = []
                for number in range(30):
                    if moving.done():
                        break
                    start = time.monotonic()
                    execute("wave", "delete", "--asset", asset, "--base-revision", revision,
                            "--start-us", 56_000_000 + number * 20_000,
                            "--end-us", 56_010_000 + number * 20_000)
                    concurrent_writes.append(round((time.monotonic() - start) * 1000, 1))
                    revision += 1
                    time.sleep(.025)
                live = moving.result()
                revisions = sorted(set(sample["revision"] for sample in live))
                assert len(revisions) > 1, (concurrent_writes, revisions)
                latencies = sorted(sample["firstBufferUs"] for sample in live[1:])
                print(json.dumps({
                    "overlappingSeeks": len(live), "overlappingWrites": len(concurrent_writes),
                    "heardRevisions": revisions,
                    "seekP95Us": latencies[math.ceil(len(latencies) * .95) - 1],
                    "foregroundEditP95Ms": sorted(concurrent_writes)[math.ceil(len(concurrent_writes) * .95) - 1],
                    "underruns": sum(sample["underruns"] for sample in live),
                }), flush=True)
            for job in seek_bg:
                job.result()


if __name__ == "__main__":
    main()
