import { useEffect, useState, type ReactNode } from "react";
import { CliActivityIndicator } from "./CliActivityIndicator";
import { idleActivity, type ActivityView } from "./cliActivity";

const commands = {
  read: { button: "读取", command: "document read", duration: 2100 },
  organize: { button: "整理", command: "document organize", duration: 3600 },
  export: { button: "导出", command: "timeline export", duration: 2500 },
} as const;

type Command = keyof typeof commands;
type Phase = Command | "complete" | "stopped" | "failed" | "idle";

const nextCommand = { read: "organize", organize: "export", export: "complete" } as const;
/** Presentation controls for the Storybook review, with simulated command events. */
export function AgentActivityPreview({ children }: { children: ReactNode }) {
  const [phase, setPhase] = useState<Phase>("idle");
  const [playing, setPlaying] = useState(false);
  const active = phase === "read" || phase === "organize" || phase === "export";
  const view: ActivityView = phase === "idle" ? idleActivity : {
    active,
    phase: active ? "working" : phase,
    call: {
      id: phase, command: active ? commands[phase].command : phase === "failed" ? "timeline export" : "",
      source: "codex", status: active ? "running" : phase, startedAt: 0,
      errorCode: phase === "failed" ? "OUTPUT_EXISTS" : undefined,
    },
  };

  function show(next: Phase) {
    setPlaying(false);
    setPhase(next);
  }

  useEffect(() => {
    if (active && playing) {
      const timer = window.setTimeout(() => setPhase(nextCommand[phase]), commands[phase].duration);
      return () => window.clearTimeout(timer);
    }
    if (phase === "complete" || phase === "stopped") {
      const timer = window.setTimeout(() => {
        setPlaying(false);
        setPhase("idle");
      }, 1100);
      return () => window.clearTimeout(timer);
    }
  }, [active, phase, playing]);

  return (
    <div className="agent-preview cli-activity-surface">
      <div className="agent-preview-window">
        {children}
        <CliActivityIndicator view={view} dismiss={() => show("idle")} />
      </div>
      <div className="agent-preview-controls" role="group" aria-label="模拟命令">
        <button type="button" className="agent-preview-play" onClick={() => {
          setPhase("read");
          setPlaying(true);
        }}>播放完整动效</button>
        <div className="agent-preview-steps">
          {(Object.keys(commands) as Command[]).map((command) => (
            <button type="button" key={command} aria-pressed={phase === command} onClick={() => show(command)}>
              {commands[command].button}
            </button>
          ))}
        </div>
        <div className="agent-preview-steps">
          <button type="button" disabled={!active} onClick={() => show("complete")}>完成</button>
          <button type="button" disabled={!active} onClick={() => show("stopped")}>停止</button>
          <button type="button" disabled={phase !== "export"} onClick={() => show("failed")}>失败</button>
        </div>
      </div>
    </div>
  );
}
