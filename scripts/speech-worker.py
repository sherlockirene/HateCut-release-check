"""Local stdio worker for independent ASR and forced-alignment profiles."""
import argparse
import contextlib
import json
import sys
import wave


def funasr_spans(spans, duration_ms):
    result = [(int(start), int(end)) for start, end in spans]
    if result:
        start, end = result[0]
        # fa-zh shifts 20 ms frames by -1.5 before producing timestamps.
        if -30 <= start < 0 < end <= duration_ms:
            result[0] = (0, end)
    return result


def run(args):
    with contextlib.redirect_stdout(sys.stderr):
        if args.mode == "transcribe":
            import numpy as np
            if args.provider == "sensevoice":
                from sensevoice_provider import SenseVoice
                model = SenseVoice(args.weights, args.device, args.threads)
            else:
                from faster_whisper import WhisperModel
                model = WhisperModel(args.weights, device=args.device,
                                     compute_type=args.precision, cpu_threads=args.threads,
                                     local_files_only=True)
        else:
            from funasr import AutoModel
            model = AutoModel(model=args.weights, device=args.device, ncpu=args.threads,
                              disable_update=True, trust_remote_code=False)

    def infer(request):
        if request["op"] != args.mode:
            raise ValueError("不支持的语音任务")
        if args.mode == "transcribe":
            with wave.open(request["audio"], "rb") as audio:
                if (audio.getnchannels(), audio.getsampwidth(), audio.getframerate()) != (1, 2, 16000):
                    raise ValueError("需要 16 kHz 单声道 PCM16")
                samples = np.frombuffer(audio.readframes(audio.getnframes()), dtype="<i2")
            normalized = samples.astype(np.float32) / 32768
            if args.provider == "sensevoice":
                return model.recognize(normalized, request)
            segments, _ = model.transcribe(
                normalized, language="zh", beam_size=3, vad_filter=False,
                condition_on_previous_text=False,
                initial_prompt="真实访谈逐字记录，保留嗯、呃、然后、那个和重复起句。",
            )
            return {"items": [{"text": s.text.strip(), "startMs": round(s.start * 1000),
                               "endMs": round(s.end * 1000)} for s in segments if s.text.strip()]}

        units = request["units"]
        result = model.generate(input=(request["audio"], "".join(units)),
                                data_type=("sound", "text"), disable_pbar=True)
        spans = result[0]["timestamp"]
        if len(units) != len(spans):
            return {"items": []}
        with wave.open(request["audio"], "rb") as audio:
            duration_ms = audio.getnframes() * 1000 // audio.getframerate()
        return {"items": [{"text": char, "startMs": start, "endMs": end}
                          for char, (start, end) in zip(units, funasr_spans(spans, duration_ms))]}

    for line in sys.stdin:
        try:
            with contextlib.redirect_stdout(sys.stderr):
                response = infer(json.loads(line))
        except Exception as error:
            response = {"error": str(error)}
        print(json.dumps(response, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["transcribe", "align"])
    parser.add_argument("weights")
    parser.add_argument("--device", default="cpu")
    parser.add_argument("--precision", default="int8")
    parser.add_argument("--provider", choices=["faster-whisper", "sensevoice"], default="faster-whisper")
    parser.add_argument("--threads", type=int, default=4)
    run(parser.parse_args())
