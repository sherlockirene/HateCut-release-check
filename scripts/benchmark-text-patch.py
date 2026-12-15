"""Compare two local CLI builds on the same generated, disposable one-minute project."""
import json
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def run(binary, *args):
    stdout = subprocess.check_output([binary, "--project", project, *args])
    return json.loads(stdout)["result"]


with tempfile.TemporaryDirectory() as directory:
    root = Path(directory)
    project = root / "test.podedit"
    audio = root / "speech.wav"
    payload = root / "input.json"
    old, new = sys.argv[1:]
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    "anullsrc=r=48000:cl=mono", "-t", "60", audio], check=True)
    run(old, "project", "create")
    run(old, "asset", "add", "--input", audio)
    words = [{"id": str(i), "text": f"片段{i:04d}。", "startUs": i*50000,
              "endUs": i*50000+45000} for i in range(1200)]
    payload.write_text(json.dumps({"words": words}))
    run(old, "track", "put-document", "--asset", "asset-1", "--stream", "0", "--input", payload)
    info = run(old, "document", "info")
    for count in (1, 20, 100):
        ops = [{"op": "delete", "at": {"quote": w["text"]}} for w in words[1::11][:count]]
        payload.write_text(json.dumps({"baseRevision": info["revision"], "baseChange": info["change"],
                                       "operations": ops}))
        for binary in (old, new):
            elapsed = []
            for i in range(4):
                start = time.perf_counter()
                result = run(binary, "document", "patch", "--input", payload)
                elapsed.append(time.perf_counter()-start)
                assert [c["original"] for c in result["changes"]] == [op["at"]["quote"] for op in ops]
                assert not result["applied"]
            print(count, binary, round(statistics.median(elapsed[1:])*1000, 1), "ms", flush=True)
