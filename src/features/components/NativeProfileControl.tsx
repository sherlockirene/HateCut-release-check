import { SlidersHorizontal } from "lucide-react";
import type { NativeProfiles } from "../../platform/nativeComponents";

export type { NativeProfiles } from "../../platform/nativeComponents";

export function NativeProfileControl({ data, busy, onChange }: {
  data: NativeProfiles;
  busy: boolean;
  onChange: (id: string) => void;
}) {
  const items = [...new Map((data.profiles ?? []).map(item => [item.id, item])).values()];
  const current = items.find(item => item.id === data.current);
  const python = data.python;
  const selected = data.current === "python" ? "python" : current && !current.managed ? current.id : "auto";
  const choices = items.map(item => ({
    id: item.managed ? "auto" : item.id,
    label: item.name + " · " + item.version + " · " + item.id.slice(0, 8) + (item.managed ? "（默认）" : ""),
  }));
  if (data.automatic && !items.some(item => item.managed) && (data.nativeReady !== false || selected === "auto")) {
    choices.unshift({ id: "auto", label: data.automatic.split(" · ").slice(0, 2).join(" · ") });
  }
  if (python?.available) choices.push({ id: "python", label: "Python" });
  const hasCurrent = choices.some(item => item.id === selected);
  const canChoose = !data.override && choices.length > 1;
  const value = data.override ? "指定配置" : choices.find(item => item.id === selected)?.label ?? "自动";
  const note = data.override ? "指定的语音配置优先，不能切换。"
    : data.fallback ? (data.automatic || data.current ? "所选后端不可用，已回退至自动配置。" : "所选后端不可用。") +
      (python?.pinned ? python.reason ?? "" : "")
    : python?.detected !== false && python?.reason ? python.reason
    : selected === "python" ? "使用本机语音环境，下方管理原生组件。"
    : current && !current.managed ? "使用独立方案，下方管理默认组件。"
    : canChoose ? "切换后用于后续任务。" : "";
  if (!choices.length && !note) return null;
  return <div className="component-engine">
    <div className="component-name">
      <SlidersHorizontal size={18} aria-hidden />
      <div><strong>推理后端</strong>{note && <small>{note}</small>}</div>
    </div>
    <div className="component-actions">
      {canChoose ? <select aria-label="推理后端" disabled={busy}
        value={hasCurrent ? selected : ""} onChange={event => onChange(event.currentTarget.value)}>
        {!hasCurrent && <option value="" disabled>自动 · 当前配置</option>}
        {choices.map(item => <option key={item.id} value={item.id}>{item.label}</option>)}
      </select> : <span>{value}</span>}
      {!data.override && (data.fallback || (selected !== "auto" && !choices.some(item => item.id === "auto") && (python?.pinned || current))) &&
        <button type="button" disabled={busy} onClick={() => onChange("auto")}>恢复自动</button>}
    </div>
  </div>;
}
