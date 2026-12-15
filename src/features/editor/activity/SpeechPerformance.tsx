import {
  requestSpeechPerformance, type PerformanceReport, type SpeechPerformanceAction as Action,
} from "../../../platform/nativeEditorDiagnostics";
import { useCallback, useEffect, useRef, useState } from "react";

export type { PerformanceReport } from "../../../platform/nativeEditorDiagnostics";

export function PerformanceTable({ report }: { report: PerformanceReport }) {
  if (!report.rows.length && !report.collecting) {
    return <small>当前项目未采集。请在首页「更多 → 诊断」中开启「打开或新建项目时采集性能」，再进入项目。</small>;
  }
  if (!report.rows.length) {
    return <small>当前工程暂无样本。开始转写、对齐或补标点后，完成的请求会显示在这里。</small>;
  }
  return <>
    <table aria-label="各阶段处理耗时">
      <thead>
        <tr>
          <th scope="col">阶段</th><th scope="col">次数</th>
          <th scope="col">均值</th><th scope="col">P95</th>
          <th scope="col" title="累计耗时 ÷ 累计输入音频时长，越低越快">RTF</th>
        </tr>
      </thead>
      <tbody>{report.rows.map(row => (
        <tr key={row.label + row.backend}>
          <th scope="row">{row.label}<small>{row.backend}</small></th>
          <td>{row.count}</td>
          <td title={row.warmMeanMs === null ? undefined :
            "首请求 " + row.firstCount + " 次，非首请求均值 " + row.warmMeanMs.toFixed(1) + " ms"}>
            {row.meanMs.toFixed(1)}
          </td>
          <td>{row.p95Ms.toFixed(1)}</td>
          <td>{row.rtf?.toFixed(3) ?? "—"}</td>
        </tr>
      ))}</tbody>
    </table>
    <small>每组最近 {report.limit} 次成功处理，耗时单位 ms。模型请求含进程通信，首次可能含加载。</small>
    <small>RTF = 耗时 ÷ 输入音频时长，越低越快。含上下文和重试，不代表整集耗时。</small>
  </>;
}

export async function performanceAction(path: string, action: Action) {
  const report = await requestSpeechPerformance(path, action);
  return { report, feedback: action === "copy" ? "已复制性能统计" : action === "clear" ? "已清空当前工程统计" : action === "stop" ? "已停止采集，保留已有统计" : "" };
}

// Mounted only when Task Overview and its details section are open. A click supersedes
// any in-flight refresh; it copies (and displays) one fresh, atomic snapshot.
export default function SpeechPerformance({ path }: { path: string }) {
  const [report, setReport] = useState<PerformanceReport>();
  const [feedback, setFeedback] = useState("");
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  const sequence = useRef(0);
  const running = useRef<Action | null>(null);

  const run = useCallback(async (action: Action) => {
    if (running.current && (running.current !== "read" || action === "read")) return;
    const token = ++sequence.current;
    running.current = action;
    if (action !== "read") {
      setBusy(true);
      setFeedback("");
    }
    try {
      const result = await performanceAction(path, action);
      if (token !== sequence.current) return;
      setFailure("");
      setReport(result.report);
      if (action !== "read") setFeedback(result.feedback);
    } catch {
      if (token !== sequence.current) return;
      if (action === "read") setFailure("读取统计失败，稍后自动重试。");
      else setFeedback(action === "copy" ? "复制失败，请重试。" : action === "stop" ? "停止采集失败，请重试。" : "清空失败，请重试。");
    } finally {
      if (token === sequence.current) {
        running.current = null;
        setBusy(false);
      }
    }
  }, [path]);

  // Once stopped this report can change only on explicit user action or re-entry.
  const stopped = report?.collecting === false;
  useEffect(() => {
    if (stopped) return;
    void run("read");
    const timer = window.setInterval(() => void run("read"), 2000);
    return () => {
      window.clearInterval(timer);
      sequence.current++;
      running.current = null;
    };
  }, [run, stopped]);

  return <section className="speech-performance" aria-label="本地语音性能">
    <div className="agent-debug-row">
      <strong>本地语音性能</strong>
      <div className="agent-debug-actions">
        {report?.collecting && <button type="button" disabled={busy} onClick={() => void run("stop")}>停止本次采集</button>}
        <button type="button" disabled={busy || !report?.rows.length}
          onClick={() => void run("clear")}>清空</button>
        <button type="button" disabled={busy || !report?.rows.length}
          onClick={() => void run("copy")}>复制统计</button>
      </div>
    </div>
    <small>当前工程 · 本次桌面进程{report?.collecting ? " · 采集中，每 2 秒刷新" : report?.rows.length ? " · 已停止采集" : ""}</small>
    {failure ? <small role="alert">{failure}</small> :
      report ? <PerformanceTable report={report} /> : <small>正在读取…</small>}
    {feedback && <small role="status">{feedback}</small>}
  </section>;
}
