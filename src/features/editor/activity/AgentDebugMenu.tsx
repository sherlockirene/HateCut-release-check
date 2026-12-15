import {
  readAgentDebugFiles, openOrCopyAgentDebugFile, type AgentDebugAction as Action, type AgentDebugFiles as DebugFiles,
} from "../../../platform/nativeEditorDiagnostics";
import { CodeXml } from "lucide-react";
import { useId, useState } from "react";

export const showDebugMenu = import.meta.env.DEV;

function errorMessage(error: unknown) {
  return typeof error === "object" && error && "message" in error
    ? String(error.message)
    : String(error);
}

export default function AgentDebugMenu({ path }: { path: string }) {
  const id = useId();
  const [files, setFiles] = useState<DebugFiles>();
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState("");

  async function refresh() {
    try {
      setFiles(await readAgentDebugFiles(path));
    } catch (error) {
      setFiles(undefined);
      setFeedback(errorMessage(error));
    }
  }

  async function act(action: Action, session?: string) {
    setBusy(true);
    setFeedback("");
    try {
      await openOrCopyAgentDebugFile(path, action, session);
      if (action === "copyPath") setFeedback("已复制文件路径");
    } catch (error) {
      setFeedback(errorMessage(error));
    } finally {
      setBusy(false);
    }
  }

  function fileActions(label: string, available: boolean, session?: string) {
    return <div className="agent-debug-actions">
      <button type="button" disabled={busy || !available} aria-label={`打开${label}`}
        onClick={() => void act("open", session)}>打开</button>
      <button type="button" disabled={busy || !available} aria-label={`复制${label}路径`}
        onClick={() => void act("copyPath", session)}>复制路径</button>
    </div>;
  }

  if (!showDebugMenu) return null;
  return <>
    <button type="button" className="speech-model-toggle" popoverTarget={id}
      aria-label="开发" title="查看 Agent 调试文件">
      <CodeXml size={13} aria-hidden="true" /><span>开发</span>
    </button>
    <section id={id} popover="auto" className="speech-model-panel agent-debug-panel" aria-label="开发"
      onToggle={(event) => {
        const visible = event.currentTarget.matches(":popover-open");
        if (import.meta.env.DEV && visible) {
          setFeedback("");
          void refresh();
        }
      }}>
      {import.meta.env.DEV && <>
        <div className="agent-debug-row">
          <div><strong>Agent 进度</strong>
            {files && !files.progress && <small>还没有保存进度</small>}
          </div>
          {fileActions("进度文件", Boolean(files?.progress))}
        </div>
        <div className="agent-debug-sessions">
          <strong>Codex 会话记录</strong>
          {files?.sessions.length === 0 && <small>Codex 确认工程后，会话会自动显示在这里</small>}
          {files?.sessions.map(session => <div className="agent-debug-row" key={session.id}>
            <div className="agent-debug-name">
              <span title={session.title ?? session.id}>{session.title ?? session.id.slice(0, 8)}</span>
              {!session.available && <small>本机未找到记录文件</small>}
            </div>
            {fileActions(`会话 ${session.title ?? session.id.slice(0, 8)}`, session.available, session.id)}
          </div>)}
        </div>
        {feedback && <small role="status">{feedback}</small>}
      </>}
    </section>
  </>;
}
