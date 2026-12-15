"""Silero VAD over the same local PCM contract as transcription. Never trim audio."""
import json
import sys
import wave

import numpy as np
from faster_whisper.vad import get_speech_timestamps


def detect(request):
    if request["op"] != "vad":
        raise ValueError("不支持的检测任务")
    with wave.open(request["audio"], "rb") as audio:
        if (audio.getnchannels(), audio.getsampwidth(), audio.getframerate()) != (1, 2, 16000):
            raise ValueError("需要 16 kHz 单声道 PCM16")
        pcm = np.frombuffer(audio.readframes(audio.getnframes()), dtype="<i2")
    speech = get_speech_timestamps(pcm.astype(np.float32) / 32768,
                                   min_speech_duration_ms=0, min_silence_duration_ms=150,
                                   speech_pad_ms=0)
    return {"spans": [{"startMs": s["start"] // 16, "endMs": s["end"] // 16}
                      for s in speech if s["end"] // 16 > s["start"] // 16]}


if __name__ == "__main__":
    for line in sys.stdin:
        try:
            print(json.dumps(detect(json.loads(line))), flush=True)
        except Exception as error:
            print(json.dumps({"error": str(error)}), flush=True)
