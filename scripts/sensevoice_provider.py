"""SenseVoiceSmall ONNX adapter. Only this module knows sherpa-onnx labels."""
from pathlib import Path


class SenseVoice:
    def __init__(self, weights, device, threads):
        if device != "cpu":
            raise ValueError("此 SenseVoiceSmall 模型配置使用 CPU")
        import sherpa_onnx
        root = Path(weights)
        self.recognizer = sherpa_onnx.OfflineRecognizer.from_sense_voice(
            model=str(root / "model.int8.onnx"),
            tokens=str(root / "tokens.txt"),
            language="zh", use_itn=False, num_threads=threads, provider="cpu",
        )

    def recognize(self, samples, request):
        stream = self.recognizer.create_stream()
        stream.accept_waveform(16000, samples)
        self.recognizer.decode_stream(stream)
        decoded = stream.result
        duration = len(samples) * 1000 // 16000
        left = request.get("ownedStartMs", 0)
        right = min(duration, request.get("ownedEndMs", duration))
        tokens = [(token, round(t * 1000)) for token, t in zip(decoded.tokens, decoded.timestamps)]
        items = []
        group = []
        for token, clock in tokens:
            if not left <= clock < right:
                continue
            if token.strip() and group and clock - group[-1][1] >= 400:
                items.append(segment(group, right))
                group = []
            if group or token.strip():
                group.append((token, clock))
        if group:
            items.append(segment(group, right))
        # Exact bounds are absent in some model exports. Whole-window fallback
        # is safe only when this job owns the entire input.
        if not tokens and decoded.text.strip() and left == 0 and right == duration:
            items = [{"text": decoded.text.strip(), "startMs": 0, "endMs": right}]

        emotion = decoded.emotion.removeprefix("<|").removesuffix("|>").lower()
        known = {"happy", "sad", "angry", "fearful", "disgusted", "surprised"}
        annotations = []
        if items and emotion in known:
            annotations.append(dict(kind="emotion", value=emotion, startMs=left, endMs=right))
        return {"items": items, "annotations": annotations}


def segment(group, limit):
    return {
        "text": "".join(token for token, _ in group).strip(),
        "startMs": group[0][1],
        "endMs": min(limit, group[-1][1] + 120),
    }
