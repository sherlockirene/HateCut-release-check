import { AudioLines, Pause, StepForward, BookOpen, Check, CircleAlert, Download, ListTree, Scissors, Square, X } from "lucide-react";
import type { ActivityView } from "./cliActivity";
import "./CliActivityIndicator.css";

const actions = {
  read: { message: "读取文稿", icon: BookOpen },
  organize: { message: "整理文稿", icon: ListTree },
  chapter: { message: "整理章节", icon: ListTree },
  edit: { message: "剪辑音频", icon: Scissors },
  export: { message: "导出 WAV", icon: Download },
};

function describe(command: string) {
  if (import.meta.env.DEV) {
    if (command === "demo open") return { message: "打开临时项目", icon: BookOpen };
    if (command === "demo start") return { message: "启动转写", icon: AudioLines };
    if (command === "demo seek") return { message: "定位到 00:32", icon: StepForward };
    if (command === "demo pause") return { message: "暂停语音处理", icon: Pause };
  }
  if (command.endsWith(" export")) return actions.export;
  if (command === "document organize") return actions.chapter;
  if (command === "document patch") return { message: "处理剪辑方案", icon: Scissors };
  if (command === "outline read") return { message: "读取大纲", icon: ListTree };
  if (command === "mark find") return { message: "查找标记", icon: ListTree };
  if (command === "document correct") return { message: "校正文稿", icon: ListTree };
  if (command.startsWith("outline ")
    || command.startsWith("mark ")
    || command.startsWith("paragraph ")) return actions.organize;
  if (["document info", "document read", "document find", "timeline document"].includes(command)) {
    return actions.read;
  }
  return actions.edit;
}

function errorDetail(code?: string | null) {
  switch (code) {
    case "OUTPUT_EXISTS": return "同名文件已存在";
    case "ARGUMENT_REQUIRED": return "命令缺少必需参数";
    case "PROJECT_BUSY": return "工程正在保存另一项更改";
    case "INVALID_JSON": return "命令的输入格式有误";
    case "MEDIA_NOT_FOUND": return "找不到本地音频素材";
    case "STALE_TEXT_RANGE": return "文稿已更新，请重新定位后再试";
    default: return code ? `命令返回错误（${code}）` : "命令执行失败";
  }
}

export function CliActivityIndicator({ view, dismiss }: { view: ActivityView; dismiss(): void }) {
  const { phase, active, call } = view;
  const source = call?.source === "codex" ? "Codex" : "CLI";
  const action = call && describe(call.command);
  const Icon = phase === "working" ? action?.icon : phase === "complete" ? Check
    : phase === "stopped" ? Square : phase === "failed" ? CircleAlert : undefined;
  const message = phase === "working" ? `正在${action?.message}` : phase === "complete" ? "已完成"
    : phase === "stopped" ? "已停止" : `${action?.message === "导出 WAV" ? "导出" : action?.message ?? "操作"}失败`;

  return <>
    <div className="agent-preview-halo" aria-hidden="true" data-active={active} data-phase={phase}>
      <div className="agent-preview-bloom"><i /></div>
      <div className="agent-preview-rim" />
      <div className="agent-preview-pulse" />
    </div>
    <div className="agent-preview-message" data-active={active} data-phase={phase}>
      <div className={Icon ? "agent-preview-receipt" : undefined} role="status">
        {Icon && <>
          <span className="agent-preview-icon"><Icon size={17} aria-hidden="true" /></span>
          <span className="agent-preview-copy" key={`${call?.id}:${phase}`}>
            <span><strong>{source}</strong> {message}</span>
            {phase !== "failed" && call?.command && <code>{call.command}</code>}
            {phase === "failed" && <small>{errorDetail(call?.errorCode)}</small>}
          </span>
          {phase === "working" && <span className="agent-preview-meter" aria-hidden="true"><i /><i /><i /></span>}
        </>}
      </div>
      {phase === "failed" && <button type="button" aria-label="关闭失败提示" onClick={dismiss}>
        <X size={16} aria-hidden="true" />
      </button>}
    </div>
  </>;
}
