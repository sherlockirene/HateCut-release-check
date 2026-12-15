#!/usr/bin/env python3
"""Convert podcastctl's diagnostic pipeline matrix JSON on stdin to numeric CSV.

No transcripts, project ids, paths, wall dates or worker identifiers are copied.
"""
import csv
import json
import sys


def middle(rows, duration):
    # Use published source boundaries, not the padded WAVs. Require continuous
    # coverage so missing commits cannot inflate the observed rate.
    chunks = sorted(rows, key=lambda e: e["source_start_us"])
    ends = []
    cursor = 0
    clock = 0
    for row in chunks:
        if row["source_start_us"] != cursor:
            break
        cursor = row["source_end_us"]
        clock = max(clock, row["end_us"])
        if not ends and cursor * 5 >= duration:
            ends.append((cursor, clock))
        if cursor * 5 >= 4 * duration:
            start, at = ends[0]
            return round((cursor - start) / (clock - at), 4) if clock > at else None
    return None


def data(n, r, duration):
    trace = r["timeline"]
    schedule = r["schedule"]
    threads = schedule["threads"]
    rss = schedule["workerPeakRssBytes"]
    if schedule["evidence"] != "worker_reply" or not r["pipeline"]:
        raise ValueError("expected instrumented pipeline worker receipts")
    events = trace["events"]

    def lane(kind, name=None):
        return [e for e in events if e["lane"] == kind and (not name or e["label"] == name)]

    def key(e):
        return (e["id"], e["source_start_us"], e["source_end_us"])

    asr = lane("asr")
    # Pair each actual invocation with the most recent identical ready input.
    # Failed drafts have negative ids, so cannot match a real invocation.
    ready = {}
    for event in lane("input_ready"):
        ready.setdefault(key(event), []).append(event)
    used = []
    for request in asr:
        matching = ready[key(request)]
        prior = [e for e in matching if e["end_us"] <= request["start_us"]]
        if not prior:
            raise ValueError("unmatched ASR input")
        used.append(prior[-1])
        matching.remove(prior[-1])
    wait = [max(0, y["end_us"] - x["end_us"]) for x, y in zip(asr, used[1:])]
    gaps = [b["start_us"] - a["end_us"] for a, b in zip(asr, asr[1:])]
    buffered = [sum(1 for e in used if e["end_us"] <= a["end_us"]) - i - 1
                for i, a in enumerate(asr)]
    early = [slot["end_us"] <= a["end_us"] for a, slot in zip(asr, used[2:])]
    saved = [e for e in lane("commit") if e.get("purpose") == "asr"]
    mark = r["matchesFirst"]
    row = {
        "round": n, "audio_s": duration / 1e6, "windows": schedule["lookaheadWindows"],
        **{k: threads.get(k) for k in ("transcribe", "align", "vad", "punctuate")},
        "seek": int(schedule["simulatedSeek"]),
        "total_s": trace["total_us"] / 1e6, "first_s": trace["first_text_us"] / 1e6,
        "middle_asr_x": middle(saved, duration),
        "middle_fa_x": middle(lane("publish", "align"), duration),
        "cpu_s": round(r["cpuMs"] / 1000, 4),
        **{k + "_peak_MiB": round(rss[k] / 1048576, 2) if k in rss else None
           for k in ("transcribe", "align", "vad", "punctuate")},
        "pcm_launches": r["pcmDecoderLaunches"], "prefetched_blocks": r["prefetchedBlocks"],
        "used_wav": len(used), "unused_wav": sum(map(len, ready.values())),
        "ready_by_previous_end": wait.count(0), "ready_by_two_before": sum(early),
        "two_opportunities": len(early), "max_waiting_at_asr_end": max(buffered),
        "ready_shortfall_ms": sum(wait) / 1000, "largest_shortfall_ms": max(wait, default=0) / 1000,
        "asr_gap_ms": sum(gaps) / 1000, "largest_gap_ms": max(gaps, default=0) / 1000,
        "yield_ms": sum(e["end_us"] - e["start_us"] for e in lane("priority")) / 1000,
        "asr_windows": r["asrWindowCount"], "word_units": r["wordCount"],
        **{k: r["jobs"][k] for k in ("done", "failed", "review", "cancelled", "queued", "running")},
        **{"match_" + k: int(mark[k]) if mark else None for k in ("words", "timestamps", "cuts", "jobCounts")},
    }
    for name in ("jump", "repeat"):
        probes = lane("seek", name)
        for i in range(3):
            e = probes[i] if i < len(probes) else None
            row[f"{name}{i+1}_miss"] = int(e["purpose"] == "miss") if e else None
            row[f"{name}{i+1}_ms"] = (e["end_us"] - e["start_us"]) / 1000 if e else None
    return row


# Same ordering as src-tauri/src/perf/preset.rs.
MATRIX = ("144,244,162j,262j,242,142,264j,164j,142j,242j,164,264,244j,144j,262,162,"
          "162,262,144j,244j,264,164,242j,142j,164j,264j,142,242,262j,162j,244,144,"
          "242j,142j,264,164,144j,244j,162,262,244,144,262j,162j,164j,264j,142,242")
PLANS = {
    "--quick": [("quick", "144,144j,144j,144,144,144j")],
    "--matrix": [("matrix", MATRIX)],
    "--long": [("long", "144j,242j,142j"), ("check", "144j,142j,242j,244j,144j")],
}


def validate(doc, plan):
    result = doc.get("result", {})
    rows = result.get("rounds", [])
    if (not doc.get("ok") or result.get("comparison") != "pipelineMatrix"
            or result.get("stream") != 0 or result.get("backend") != "onnx-cpu"
            or not result.get("freshWorkers") or not result.get("freshProjectCache")
            or [r.get("case") for r in rows] != plan.split(",")):
        raise ValueError("unexpected matrix or source")
    for row in rows:
        key = row["case"]
        schedule = row["schedule"]
        expect = dict(transcribe=int(key[1]), align=int(key[2]), vad=1, punctuate=1)
        if (schedule["lookaheadWindows"] != int(key[0]) or schedule["threads"] != expect
                or schedule["simulatedSeek"] != key.endswith("j")
                or not all(schedule["workerPeakRssBytes"].get(k, 0) > 0 for k in expect)):
            raise ValueError("incomplete configuration receipt")
        if key.endswith("j"):
            probes = [e["label"] for e in row["timeline"]["events"] if e["lane"] == "seek"]
            if probes != ["jump", "repeat"] * 3:
                raise ValueError("incomplete jump probes")


def summarize(rows):
    from statistics import median
    groups = {}
    for row in rows:
        code = "".join(str(row[k]) for k in ("windows", "transcribe", "align"))
        groups.setdefault(code + ("j" if row["seek"] else ""), []).append(row)
    print("档位（窗/转写/对齐，j=跳听） · 轮数 · 全程/首段中位秒 · 冷跳中位/最大毫秒 · 与首轮输出不一致轮数")
    for key, group in sorted(groups.items()):
        cold = [r[f"jump{i}_ms"] for r in group for i in range(1, 4) if r[f"jump{i}_miss"]]
        seek = f"{median(cold):.1f}/{max(cold):.1f} (n={len(cold)})" if cold else "—"
        diff = sum(any(v == 0 for k, v in r.items() if k.startswith("match_")) for r in group)
        print(f"{key:4} · {len(group)} · {median(r['total_s'] for r in group):.3f}/"
              f"{median(r['first_s'] for r in group):.3f} · {seek} · {diff}", flush=True)


def run(args):
    import hashlib
    import os
    import platform
    import shutil
    import subprocess
    import tempfile
    from pathlib import Path

    if len(args) not in (2, 4) or args[0] not in PLANS or len(args) == 4 and args[2] != "--cli":
        raise SystemExit("用法：bash scripts/native-speech/benchmark.sh --quick|--matrix|--long 录音文件 [--cli 已绑定的诊断版podcastctl]")
    media = Path(args[1]).resolve()
    if not media.is_file():
        raise SystemExit("找不到本地录音。")
    base = Path(__file__).resolve().parent
    if len(args) == 4:
        cli = Path(args[3]).resolve()
        if not cli.is_file() or not os.access(cli, os.X_OK):
            raise SystemExit("找不到可执行的本机诊断版 podcastctl。")
        help_text = subprocess.run([cli, "perf", "speech", "--help"], capture_output=True)
        if help_text.returncode or b"--pipeline-matrix" not in help_text.stdout:
            raise SystemExit("此 CLI 没有矩阵功能，0.1.13 内置版不支持。请使用同版诊断构建。")
        prefix = [cli, "perf", "speech", "--backend", "onnx"]
    else:
        if not shutil.which("cargo") or subprocess.call(
                ["xcode-select", "-p"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL):
            raise SystemExit("需要已有离线 Rust/Xcode 开发环境，或通过 --cli 指定同版诊断 CLI；0.1.13 内置版不支持。")
        prefix = ["bash", base / "native-speech/compare-asr.sh"]
    dest_dir = Path(os.environ.get("PODCAST_BENCH_RESULTS") or Path.home() / "Downloads")
    out = Path(tempfile.mkdtemp(prefix="PodcastResults-", dir=dest_dir))
    # No acquisition or modification of an installed component, no source path
    # in output, and no fingerprinting work inside a timed window.
    before = media.stat()
    try:
        for name, plan in PLANS[args[0]]:
            print(f"{name} · {len(plan.split(','))} 轮，固定第 0 流。", file=sys.stderr)
            proc = subprocess.run(prefix + ["--pipeline-matrix", plan, "--input", media, "--stream", "0"],
                                  cwd=base.parent, stdout=subprocess.PIPE)
            if proc.returncode:
                raise SystemExit("诊断未完成。请核对模型、匹配头文件、磁盘和已绑定 worker；普通 CLI 即使有帮助条目也不能代替。")
            doc = json.loads(proc.stdout)
            validate(doc, plan)
            r = doc["result"]
            arch = {"arm64": "aarch64", "x86_64": "x86_64"}.get(platform.machine())
            if not arch or r["arch"] != arch:
                raise SystemExit("诊断 CLI 与当前原生架构不符。不要通过 Rosetta 测量。")
            if args[0] == "--long" and (r["durationUs"] != 1799015000 or any(
                    sum(e["lane"] == "waveform" for e in t["timeline"]["events"]) != 3 for t in r["rounds"])):
                raise SystemExit("长测需要已制作的 1799.015 秒三轨样本，不会自动循环或改写素材。")
            if args[0] != "--long" and r["durationUs"] != 302881000:
                print("时长与 302.881 秒参考不同，请勿视为严格同源对照。", file=sys.stderr)
            rows = [data(i, trial, r["durationUs"]) for i, trial in enumerate(r["rounds"], 1)]
            digest = hashlib.sha256()
            with media.open("rb") as source:
                for block in iter(lambda: source.read(1024 * 1024), b""):
                    digest.update(block)
            after = media.stat()
            if (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns) != (
                    after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns):
                raise SystemExit("源文件发生变化，请重新测试。")
            cpu = subprocess.run(["/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"],
                                 capture_output=True, text=True).stdout.strip()
            doc["machine"] = {"cpu": cpu, "macOS": platform.mac_ver()[0], "inputSha256": digest.hexdigest()}
            print(f"{r['arch']} · {cpu} · {r['profile']} · {r['durationUs']/1e6:.3f} 秒")
            print("Intel 参考为原生 ONNX 1.0.4；若组件版本不同，差异不能只归因于芯片。")
            with (out / (name + ".json")).open("x") as dest:
                json.dump(doc, dest, ensure_ascii=False, separators=(",", ":"))
            with (out / (name + ".csv")).open("x", newline="") as dest:
                writer = csv.DictWriter(dest, fieldnames=rows[0].keys(), lineterminator="\n")
                writer.writeheader()
                writer.writerows(rows)
            summarize(rows)
            if not r["matches"]:
                print("有差异：请先检查 matchesFirst 和 timingVsFirst。")
            if r["hasFailuresOrReview"]:
                print("有失败或待核对任务，结果一致不代表完全准确。")
            print(f"保存位置：{out.name}/{name}.json、{name}.csv（默认在「下载」目录）")
    finally:
        if not any(out.iterdir()):
            out.rmdir()


def main():
    doc = json.load(sys.stdin)
    if not doc["ok"] or doc["result"]["comparison"] != "pipelineMatrix":
        raise ValueError("expected a completed speech pipeline matrix")
    result = doc["result"]
    for n, trial in enumerate(result["rounds"], 1):
        row = data(n, trial, result["durationUs"])
        if n == 1:
            out = csv.DictWriter(sys.stdout, fieldnames=row.keys(), lineterminator="\n")
            out.writeheader()
        out.writerow(row)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--run"]:
        try:
            run(sys.argv[2:])
        except (OSError, ValueError, KeyError, TypeError, IndexError):
            raise SystemExit("无法验证本机诊断或输出结果，请检查组件、三次跳听、时长和文件权限。")
    else:
        main()
