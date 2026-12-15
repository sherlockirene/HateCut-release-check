import { useState, type ReactNode } from "react";
import { ArrowLeft, AudioLines, Copy, Download, PanelLeft, PanelRight, Redo2, Undo2 } from "lucide-react";
import { AppearanceControl } from "../../../shared/theme/AppearanceControl";
import type { SourceTrack, WaveActions } from "../../../shared/multitrack";
import type { EditorPlayback } from "../../playback/useEditorPlayback";
import type { useEditorLayout } from "./EditorWorkspace";

export function EditorToolbar({ layout, title, subtitle, onHome, versionControl, onCopyCodex, setCodexFeedback,
  sourceTrack, waveActions, speechReview, playback, history, view, changeView }: {
  layout: ReturnType<typeof useEditorLayout>;
  title: string;
  subtitle?: string;
  onHome?: (stop: () => void) => void;
  versionControl?: ReactNode;
  onCopyCodex?: () => Promise<void>;
  setCodexFeedback(message: string): void;
  sourceTrack?: SourceTrack;
  waveActions?: WaveActions;
  speechReview: boolean;
  playback: Pick<EditorPlayback, "stop" | "ready" | "download" | "hasEditedAudio">;
  history: { busy: boolean; canUndo: boolean; canRedo: boolean; undo(): void; redo(): void };
  view: "edit" | "source";
  changeView(next: "edit" | "source"): void;
}) {
  const { sidebarVisible, showMarks, showReview, canReview } = layout;
  const { ready, download } = playback;
  const actions = waveActions ?? history;
  const [copyingCodex, setCopyingCodex] = useState(false);
  return (
    <header className="editor-command" aria-label="剪辑工具栏">
      <button type="button" className="editor-sidebar-toggle" aria-controls="editor-library-content"
        aria-expanded={sidebarVisible} aria-label={sidebarVisible ? "隐藏侧栏" : "显示侧栏"}
        title={sidebarVisible ? "隐藏侧栏" : "显示侧栏"} onClick={layout.toggleLibrary}>
        <PanelLeft size={17} aria-hidden />
      </button>
      <div className="editor-project">
        {onHome ? <button onClick={() => onHome(() => playback.stop())} disabled={history.busy} aria-label="返回首页" title="返回首页"><ArrowLeft size={17} /></button> : <AudioLines size={17} aria-hidden="true" />}
        <div><h1 title={title}>{title}</h1>
          {subtitle && <span>{subtitle}</span>}</div>
      </div>
      {(!sourceTrack || waveActions) && <div className="editor-history">
        <button onClick={() => actions.undo()} disabled={actions.busy || !actions.canUndo} aria-label="撤销" title="撤销"><Undo2 size={16} /></button>
        <button onClick={() => actions.redo()} disabled={actions.busy || !actions.canRedo} aria-label="重做" title="重做"><Redo2 size={16} /></button>
      </div>}
      <div className="editor-tools">
        <AppearanceControl />
        {versionControl}
        {onCopyCodex && <button type="button" className="editor-icon codex-handoff" disabled={copyingCodex}
          aria-label="复制给 Codex" title="复制给 Codex" onClick={async () => {
            setCopyingCodex(true);
            setCodexFeedback("");
            try {
              await onCopyCodex();
              setCodexFeedback("已复制工程提示，粘贴到 Codex 即可开始。");
            } catch (failure) {
              setCodexFeedback(typeof failure === "object" && failure && "message" in failure
                ? String(failure.message) : "无法复制工程提示。");
            } finally {
              setCopyingCodex(false);
            }
          }}>
          <Copy size={15} aria-hidden="true" /><span>复制给 Codex</span>
        </button>}
        {!sourceTrack && <div className="editor-switch" role="group" aria-label="稿件视图">
          <button aria-pressed={view === "source"} onClick={() => changeView("source")}>源稿</button>
          <button aria-pressed={view === "edit"} onClick={() => changeView("edit")}>剪后稿</button>
        </div>}
        <button className="editor-icon" aria-pressed={showMarks} onClick={layout.toggleMarks}>剪辑痕迹</button>
        {(!sourceTrack || waveActions) && <button className="editor-export" onClick={waveActions ? waveActions.export : download} disabled={!ready || (waveActions ? waveActions.busy : !playback.hasEditedAudio)}><Download size={15} /> 导出 WAV</button>}
        {canReview && <button type="button" className="editor-icon" title="核对总览"
          aria-label={speechReview ? "语音核对" : "剪辑痕迹总览"} aria-expanded={showReview} aria-controls="editor-speech-review"
          onClick={layout.toggleReview}>
          <PanelRight size={17} aria-hidden />
        </button>}
      </div>
    </header>
  );
}
