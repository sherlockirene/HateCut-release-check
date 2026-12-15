import { readSpeechTaskTimes, type TaskTimes, type TaskTimeMeter as Meter } from "../../../platform/nativeEditorDiagnostics";
import { useEffect, useState } from "react";

const stages = {
  prepare: "音频准备", vad: "语音检测", transcribe: "转写",
  align: "字级对齐", annotate: "情绪分析", punctuate: "补标点",
};
const states = {
  idle: "尚未开始", running: "处理中", paused: "已暂停", finished: "已结束", interrupted: "已中断",
};
export type { TaskTimes } from "../../../platform/nativeEditorDiagnostics";

function duration(ms: number) {
  if (ms < 1000) return ms < 1 ? "<1 毫秒" : Math.floor(ms) + " 毫秒";
  const tenths = Math.floor(ms / 100);
  if (tenths < 600) return (ms / 1000).toFixed(2) + " 秒";
  const pad = (value: number) => String(value).padStart(2, "0");
  const hours = Math.floor(tenths / 36000);
  return (hours ? hours + ":" : "") + pad(Math.floor(tenths / 600) % 60) + ":" +
    pad(Math.floor(tenths / 10) % 60) + "." + tenths % 10;
}

function Reading({ value }: { value?: Meter }) {
  return <dd data-active={value?.running ? true : undefined}>
    {!!value?.running && <span className="task-time-running" aria-label="运行中" />}
    {value?.count ? duration(value.ms) : "—"}
  </dd>;
}

export function TimingSummary({ value }: { value?: TaskTimes | null }) {
  const status = value ? states[value.state] : value === null ? "暂时无法读取" : "读取中";
  return <section aria-label="项目耗时" className="task-times">
    <div className="task-time-total">
      <span>本轮语音实际耗时 <small>{status}</small></span>
      <strong>{value && value.state !== "idle" ? duration(value.elapsedMs) : "—"}</strong>
    </div>
    <dl>{(Object.keys(stages) as (keyof typeof stages)[]).map(key =>
      <div key={key}><dt>{stages[key]}</dt><Reading value={value?.stages[key]} /></div>)}
    </dl>
    <div className="task-time-note">全项目首项开始至队列排空，含等待和暂停，不含播放。分项按次累加，模型含通信，并行耗时会重叠。</div>
    <dl className="task-time-wave"><div><dt>波形生成 <small>独立计时 · 本次应用运行</small></dt>
      <Reading value={value?.waveform} /></div></dl>
  </section>;
}

export default function TaskTimings({ path, visible }: { path: string; visible: boolean }) {
  const [value, setValue] = useState<TaskTimes | null>();
  useEffect(() => {
    if (!visible) return;
    let active = true;
    let timer: number | undefined;
    // Only read the native clock when visible. No timing is inferred in React.
    async function read() {
      const result = await readSpeechTaskTimes(path).catch(() => null);
      if (!active) return;
      setValue(result?.stages && result.waveform ? result : null);
      timer = window.setTimeout(read, result?.state === "running" || result?.waveform?.running ? 300 : 850);
    }
    void read();
    return () => { active = false; window.clearTimeout(timer); };
  }, [path, visible]);
  return <TimingSummary value={value} />;
}
