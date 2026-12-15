import { Cpu } from "lucide-react";
import { useId } from "react";

import type { SpeechModels } from "../../../shared/speechQueue";

export type { SpeechModels } from "../../../shared/speechQueue";

function displayName(model: string) {
  const [runtime, weights] = model.split(" / ").map(part => part.split(/sha256:/i)[0].trim());
  const name = /^(sherpa-onnx|funasr|faster-whisper)(?:\s|$)/i.test(runtime) && weights ? weights : runtime;
  return name.toLowerCase() === "sensevoice-small" ? "SenseVoiceSmall" : name;
}

export function SpeechModelStatus({ models }: { models: SpeechModels | null }) {
  const id = useId();
  const label = models ? displayName(models.transcribe) : "模型配置不可用";
  if (!models) return <span className="speech-model-unavailable">{label}</span>;
  return <>
    <button type="button" className="speech-model-toggle" popoverTarget={id}
      title="查看当前语音模型" aria-label={`查看语音模型，转写使用 ${label}`}>
      <Cpu size={13} aria-hidden="true" /><span>{label}</span>
    </button>
    <section id={id} popover="auto" className="speech-model-panel" aria-label="当前语音模型">
      <strong>当前语音模型</strong>
      <dl>
        <dt>转写</dt><dd>{label}</dd>
        <dt>语音检测</dt><dd>{models.vad ? displayName(models.vad) : "音量检测"}</dd>
        <dt>字级对齐</dt><dd>{displayName(models.align)}</dd>
        <dt>补标点</dt><dd>{models.punctuate ? displayName(models.punctuate) : "未配置"}</dd>
      </dl>
    </section>
  </>;
}
