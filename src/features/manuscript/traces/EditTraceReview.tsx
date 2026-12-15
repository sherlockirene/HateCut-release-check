import * as Tabs from "@radix-ui/react-tabs";
import { ChevronLeft, ChevronRight, LocateFixed } from "lucide-react";
import { useState, type ReactNode } from "react";
import type { ReviewTrace } from "./traceEntries";
import "../speech/SpeechProgress.css";
import "./EditTraceReview.css";

const kindLabel = (trace: ReviewTrace) => trace.kind === "move" ? "移动" : "删除";
const reason = (trace: ReviewTrace) => trace.reason || "未记录理由";

export function EditTraceDetail({ trace, previous, next, peer, restore, selection, context, close }: {
  trace: ReviewTrace; previous?: () => void; next?: () => void;
  peer?: { label: string; jump(): void }; restore?: () => Promise<void>;
  selection?: boolean; context?: string; close(): void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  return <div className="trace-detail">
    <div className="trace-detail-heading">
      <strong>{kindLabel(trace)}痕迹</strong>
      <nav aria-label="切换剪辑痕迹">
        <button type="button" aria-label="上一处" title="上一处" disabled={!previous || busy} onClick={previous}><ChevronLeft size={15} /></button>
        <button type="button" aria-label="下一处" title="下一处" disabled={!next || busy} onClick={next}><ChevronRight size={15} /></button>
      </nav>
    </div>
    <p className="trace-reason">{reason(trace)}</p>
    {trace.text && <details><summary>{trace.text}</summary><p>{trace.text}</p></details>}
    {context && <p className="trace-context" aria-label="剪口上下文">{context}</p>}
    {error && <p role="alert">{error}</p>}
    <footer>
      {peer && <button type="button" onClick={peer.jump} disabled={busy}>{peer.label}</button>}
      {restore && trace.canRestore
        ? <button className="trace-restore" type="button" disabled={busy} onClick={async () => {
          setBusy(true);
          setError("");
          try { await restore(); close(); }
          catch (failure) {
            setError(typeof failure === "object" && failure && "message" in failure ? String(failure.message) : "无法恢复此处。");
          } finally { setBusy(false); }
        }}>{busy ? "正在恢复…" : trace.kind === "move" ? "放回原位" : selection ? "恢复所选文字和音频" : "恢复此处"}</button>
        : <small>{trace.canRestore === false ? "原位置或内容已有改动，无法安全恢复。" : "此处暂无可用的恢复操作。"}</small>}
    </footer>
  </div>;
}

export function EditTraceSidebar({ traces, active, locate }: {
  traces: readonly ReviewTrace[]; active?: string; locate(trace: ReviewTrace): void;
}) {
  const [filter, setFilter] = useState("all");
  const entries = traces.filter(trace => filter === "all" || (trace.kind === "move") === (filter === "move"));
  return <aside className="speech-review-sidebar" aria-label="剪辑痕迹总览">
    <header className="trace-list-header">
      <label>筛选<select value={filter} onChange={event => setFilter(event.target.value)}>
        <option value="all">全部痕迹</option><option value="delete">删除</option><option value="move">移动</option>
      </select></label>
      <span>{entries.length} 处</span>
    </header>
    {entries.length === 0 ? <p>这里还没有剪辑痕迹。</p> :
      <div className="speech-issues"><ul className="speech-issue-list trace-list">{entries.map(trace =>
        <li key={trace.id}><button type="button" className="speech-issue-entry trace-entry" aria-pressed={active === trace.id}
          onClick={() => locate(trace)}>
          <strong className="trace-reason">{reason(trace)}</strong>
          <span className="speech-issue-meta">{kindLabel(trace)}<LocateFixed size={13} aria-hidden="true" /></span>
          {trace.text && <span className="trace-excerpt">{trace.text}</span>}
        </button></li>)}</ul></div>}
  </aside>;
}

export function EditorReviewTabs({ tab, setTab, speech, traces }: {
  tab: "speech" | "traces"; setTab(tab: "speech" | "traces"): void; speech?: ReactNode; traces: ReactNode;
}) {
  return <Tabs.Root id="editor-review-sidebar" className="editor-review-tabs" value={tab} onValueChange={value => {
    if (value === "speech" || value === "traces") setTab(value);
  }}>
    <Tabs.List className="sidebar-tabs" aria-label="核对总览">
      {speech && <Tabs.Trigger value="speech">语音核对</Tabs.Trigger>}
      <Tabs.Trigger value="traces">剪辑痕迹</Tabs.Trigger>
    </Tabs.List>
    {speech && <Tabs.Content value="speech" className="trace-tab-content">{speech}</Tabs.Content>}
    <Tabs.Content value="traces" className="trace-tab-content">{traces}</Tabs.Content>
  </Tabs.Root>;
}
