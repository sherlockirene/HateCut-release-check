"""Write a local speech profile using already installed runtimes and model files."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


def default_path():
    for variable in ("XDG_CONFIG_HOME", "APPDATA"):
        if os.environ.get(variable):
            return Path(os.environ[variable]) / "podcast-desktop/speech.json"
    return Path.home() / ".config/podcast-desktop/speech.json"


def profile(python, weights, mode, package, model_file, provider=None):
    # Keep the venv executable's path: resolving its symlink can bypass the venv.
    python = python.expanduser().absolute()
    weights = weights.expanduser().absolute()
    binary = weights / model_file
    if not python.is_file() or not binary.is_file():
        raise SystemExit(f"{mode}: 检查 Python 解释器和模型目录 {python} / {weights}")
    runtime = subprocess.check_output(
        [python, "-c", f'import importlib.metadata as m; print(m.version("{package}"))'],
        text=True,
    ).strip()
    with binary.open("rb") as handle:
        digest = hashlib.sha256()
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    worker = Path(__file__).with_name("speech-worker.py").resolve()
    command = ["-u", str(worker), mode, str(weights)] if mode != "punctuate" else [
        "-u", str(worker.with_name("punctuation-worker.py")), str(weights),
    ]
    if provider:
        command.extend(["--provider", provider])
    return {
        "program": str(python),
        "args": command,
        "model": f"{package} {runtime} / {weights.name} / sha256:{digest.hexdigest()}",
    }


def vad_profile(python):
    python = python.expanduser().absolute()
    version = subprocess.check_output([python, "-c",
        "from faster_whisper.vad import get_vad_model; get_vad_model(); "
        "from importlib.metadata import version; print(version('faster-whisper'))"], text=True).strip()
    return {"program": str(python), "args": ["-u", str(Path(__file__).with_name("vad-worker.py").resolve())],
            "model": f"Silero VAD / faster-whisper {version}"}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--asr-provider", choices=["sensevoice", "faster-whisper"], default="sensevoice")
    parser.add_argument("--asr-python", required=True, type=Path)
    parser.add_argument("--asr-weights", required=True, type=Path)
    parser.add_argument("--vad-python", type=Path)
    parser.add_argument("--align-python", required=True, type=Path)
    parser.add_argument("--align-weights", required=True, type=Path)
    parser.add_argument("--punctuation-python", type=Path)
    parser.add_argument("--punctuation-weights", type=Path)
    parser.add_argument("--output", default=default_path(), type=Path)
    args = parser.parse_args()
    if args.output.exists():
        raise SystemExit(f"已有语音配置 {args.output}。请编辑原配置或选择另一个 --output。")
    sensevoice = args.asr_provider == "sensevoice"
    if sensevoice and not (args.asr_weights.expanduser() / "tokens.txt").is_file():
        raise SystemExit("SenseVoiceSmall 模型目录需要 tokens.txt。")
    data = {
        "transcribe": profile(args.asr_python, args.asr_weights, "transcribe",
                              "sherpa-onnx" if sensevoice else "faster-whisper",
                              "model.int8.onnx" if sensevoice else "model.bin", args.asr_provider),
        "align": profile(args.align_python, args.align_weights, "align", "funasr", "model.pt"),
    }
    if args.vad_python:
        data["vad"] = vad_profile(args.vad_python)
    if args.punctuation_weights:
        data["punctuate"] = profile(args.punctuation_python or args.asr_python, args.punctuation_weights,
                                    "punctuate", "sherpa-onnx", "model.int8.onnx")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("x", encoding="utf-8") as handle:
        json.dump(data, handle, indent=2, ensure_ascii=False)
        handle.write("\n")
    print(args.output)


if __name__ == "__main__":
    main()
