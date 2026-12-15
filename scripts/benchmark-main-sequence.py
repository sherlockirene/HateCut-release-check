#!/usr/bin/env python3
"""Create a reproducible long main-sequence project and measure the native device path."""
import argparse
import json
import math
from pathlib import Path
import re
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    database = root / "project.sqlite"
    input_path = root / "input.json"
    cli = args.cli.resolve()

    def run(*options, measure=False):
        command = [str(cli), "--project", str(database), *map(str, options)]
        start = time.perf_counter()
        result = subprocess.run(["/usr/bin/time", "-l", *command] if measure else command,
                                capture_output=True, text=True, check=False)
        elapsed = round((time.perf_counter() - start) * 1000, 1)
        response = json.loads(result.stdout)
        assert response["ok"], response
        resident = re.search(r"(\d+)\s+maximum resident set size", result.stderr) if measure else None
        return response["result"], elapsed, int(resident[1]) if resident else None

    def payload(data):
        input_path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        return input_path

    run("project", "create")
    asset, _, _ = run("asset", "add", "--input", args.fixture.resolve())
    asset_id = asset["id"]
    media = asset["media"]
    source_duration = media["durationUs"]
    assert source_duration >= 18_000_000_000, "Use a fixture of at least five hours"
    rate = 48_000
    source_frames = source_duration * rate // 1_000_000
    origin = media["startUs"] or 0
    words = [dict(id=f"cue-{i}", text=f"长素材测试字幕 {i}。", startUs=origin + i * 4_000_000,
                  endUs=origin + i * 4_000_000 + 2_000_000) for i in range(source_duration // 4_000_000)]
    run("track", "put-document", "--asset", asset_id, "--stream", media["primaryStreamIndex"],
        "--input", payload(dict(words=words)))
    mono = root / "mono.wav"
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    "sine=frequency=320:duration=1:sample_rate=48000", str(mono)], check=True)
    secondary, _, _ = run("asset", "add", "--input", mono)
    revision = run("project", "status")[0]["revision"]
    initial, _, _ = run("timeline", "compose", "--base-revision", revision, "--input", payload([
        dict(id="long", sourceId=asset_id, sourceStartFrame=0, sourceEndFrame=source_frames),
        dict(id="mono", sourceId=secondary["id"], sourceStartFrame=0, sourceEndFrame=rate),
        dict(id="repeat", sourceId=asset_id, sourceStartFrame=0, sourceEndFrame=rate),
    ]))
    spacing = source_frames // 5002
    seeded, seeded_ms, _ = run("timeline", "edit", "--base-revision", initial["revision"], "--input", payload(dict(
        op="delete_ranges", ranges=[dict(start=i * spacing, end=i * spacing + 240) for i in range(1, 5001)])))
    assert len(seeded["clips"]) == 5003
    edited, batch_ms, _ = run("timeline", "edit", "--base-revision", seeded["revision"], "--input", payload(dict(
        op="delete_ranges", ranges=[dict(start=i * spacing + 1200, end=i * spacing + 1320) for i in range(1, 1001)])))
    revision = edited["revision"]
    document, document_ms, document_rss = run("timeline", "document", measure=True)
    assert document["revision"] == revision
    total_us = edited["sampleCount"] * 1_000_000 // rate
    positions = [1_000_000, total_us // 2, total_us - 3_000_000]
    seeks = [dict(revision=revision, startUs=position, endUs=position + 120_000) for position in positions]
    cold = [run("timeline", "play-series", "--input", payload([seek]), measure=True) for seek in seeks]
    warm, _, warm_rss = run("timeline", "play-series", "--input", payload(seeks * 10), measure=True)
    delays = sorted(sample["firstBufferUs"] for sample in warm[1:])
    output = dict(revision=revision, clips=len(edited["clips"]), sourceDurationUs=source_duration,
                  documentWords=len(document["words"]), documentMs=document_ms, documentRssBytes=document_rss,
                  seed5000Ms=seeded_ms, batch1000Ms=batch_ms, coldUs=[reply[0][0]["firstBufferUs"] for reply in cold],
                  warmP95Us=delays[math.ceil(len(delays) * .95) - 1], warmRssBytes=warm_rss,
                  underruns=sum(sample["underruns"] for sample in warm) + sum(reply[0][0]["underruns"] for reply in cold))
    (root / "results.json").write_text(json.dumps(output, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(output), flush=True)


if __name__ == "__main__":
    main()
