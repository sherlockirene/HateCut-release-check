"""Local text-only CT-Transformer worker using the speech JSON-line protocol."""
import argparse
import json
import sys
from pathlib import Path

import sherpa_onnx


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("weights", type=Path)
    args = parser.parse_args()
    model = sherpa_onnx.OfflinePunctuationModelConfig(
        ct_transformer=str(args.weights / "model.int8.onnx"), num_threads=1,
    )
    config = sherpa_onnx.OfflinePunctuationConfig(model=model)
    engine = sherpa_onnx.OfflinePunctuation(config)
    for line in sys.stdin:
        try:
            request = json.loads(line)
            if request["op"] != "punctuate" or not isinstance(request["text"], str):
                raise ValueError("需要标点恢复文本")
            result = {"text": engine.add_punctuation(request["text"])}
        except Exception as error:
            result = {"error": str(error)}
        print(json.dumps(result, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    main()
