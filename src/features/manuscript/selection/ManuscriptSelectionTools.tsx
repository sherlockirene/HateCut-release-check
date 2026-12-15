import type { ReactNode, RefObject } from "react";
import type { SourceTrack, WaveActions } from "../../../shared/multitrack";
import type { CueAlignment, CueTarget } from "../speech/cueAlignment";
import type { TextSelection } from "./useTextSelection";
import SelectionTools from "./SelectionTools";

export function ManuscriptSelectionTools({ selection, documentRef, dragging, sourceTrack, waveActions,
  cueAlignment, onRetryAlignment, notice, setNotice, remove, editButtons, annotations, audition, time }: {
  selection: TextSelection;
  documentRef: RefObject<HTMLDivElement | null>;
  dragging: boolean;
  sourceTrack?: SourceTrack;
  waveActions?: WaveActions;
  cueAlignment?: ReadonlyMap<string, CueAlignment>;
  onRetryAlignment?(cues: readonly CueTarget[]): Promise<void>;
  notice: string;
  setNotice(message: string): void;
  remove(): void;
  editButtons: ReactNode;
  annotations: { buttons: ReactNode; forms: ReactNode };
  audition: ReactNode;
  time(seconds: number): string;
}) {
  const { chosen, available, partialSlices, coarseSelection, risk, active, dismissSelection } = selection;
  return (
    <SelectionTools root={documentRef} anchorOffset={partialSlices[0]?.from} ids={dragging ? [] : chosen} onDismiss={dismissSelection}>
      <div className="selection-toolbar" role="group" aria-label="选区工具">
        {editButtons}
        {annotations.buttons}
        {sourceTrack && (waveActions?.deleteText || waveActions?.deleteWords) && <button className="delete" onClick={remove}
          disabled={coarseSelection && !waveActions.deleteText || waveActions.busy || !available.length}>删除所选文字和音频</button>}
        {onRetryAlignment && chosen.some((id) => {
          const cue = cueAlignment?.get(id);
          return cue && cue.state !== "aligning";
        }) && <button onClick={() => {
          const targets = chosen.flatMap((id) => {
            const cue = cueAlignment?.get(id);
            return cue && cue.state !== "aligning" ? [cue] : [];
          });
          void onRetryAlignment(targets).then(() => setNotice("已提交选区对齐")).catch((failure) =>
            setNotice(typeof failure === "object" && failure && "message" in failure ? String(failure.message) : "暂时无法重试，请再试一次。"));
        }}>对齐选区</button>}
        <span className="toolbar-space" />
        {audition}
      </div>
      <div className="selection-status" role="status">
        <span>{active ? `选区源位置 ${time(active.start)}` : "请选择要编辑的文字"}</span>
        {coarseSelection && <span className="risk-note">{waveActions?.deleteText ? "删除时会先定位所选字的剪口。" : "选区只有句级时间，可选中整条字幕删除。"}</span>}
        {risk && <span className="risk-note">◆ {risk}</span>}
        {active?.cut && sourceTrack && <button onClick={() => sourceTrack.play(Math.max(0, active.cut!.position - .35))}>
          听接点 · {active.cut.label}
        </button>}
        {notice && <span>{notice}</span>}
      </div>
      {annotations.forms}
    </SelectionTools>
  );
}
