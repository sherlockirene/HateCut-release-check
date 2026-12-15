import { useState } from "react";
import { AudioLines, LocateFixed, Pause, Play, Square } from "lucide-react";
import type { SourceTrack, WaveActions } from "../../../shared/multitrack";
import type { AssetDrag } from "../../../shared/mainSequence";
import type { EditorPlayback } from "../../playback/useEditorPlayback";
import WaveEditTools from "../../timeline/WaveEditTools";
import WorkspaceTimeline, { clockLabel, type SequenceTimeline } from "../../timeline/WorkspaceTimeline";

export function EditorTransport({ playback, sourceTrack, waveActions, sequenceTimeline, draggedAsset,
  waveformLoading, showWave, toggleWave, setWavePoint, dismissSelection, setPrimary, first }: {
  playback: EditorPlayback;
  sourceTrack?: SourceTrack;
  waveActions?: WaveActions;
  sequenceTimeline?: SequenceTimeline;
  draggedAsset?: AssetDrag;
  waveformLoading?: boolean;
  showWave: boolean;
  toggleWave(): void;
  setWavePoint(point: "start" | "end"): void;
  dismissSelection(): void;
  setPrimary?: () => void;
  first?: string;
}) {
  const { playSequence, preview, playing, ready, total, currentPosition, followPlayback, playbackCue, levels } = playback;
  const [zoomHost, setZoomHost] = useState<HTMLDivElement | null>(null);
  const playbackLabel = sourceTrack?.preparing ? "取消缓存并停止" : playing ? "暂停播放" : "播放当前音频";
  return (
    <div className={`editor-transport${showWave ? "" : " is-compact"}`}>
      <div className="transport-strip">
        <div className="transport-playback">
          <button type="button" className="transport-play" onClick={playSequence} disabled={!ready || !total}
            aria-label={playbackLabel} title={playbackLabel}>
            {sourceTrack?.preparing ? <Square size={13} aria-hidden /> : playing ? <Pause size={16} aria-hidden /> : <Play size={16} aria-hidden />}
          </button>
          <span className="transport-time"><strong>{clockLabel(Math.min(currentPosition, total))}</strong><span> / {clockLabel(total)}</span></span>
        </div>
        {sourceTrack?.preparing && Boolean(sourceTrack.cache?.active.length) &&
          <span className="transport-cache-status" role="status">正在准备当前位置的音频</span>}
        {sourceTrack?.auditionVersion && <span className="transport-cache-status" role="status"
          title={`试听音频版本 ${sourceTrack.auditionVersion.playing} · 当前版本 ${sourceTrack.auditionVersion.current}`}>
          正在试听之前的音频版本
        </span>}
        {sourceTrack?.retryPlayback && <div className="transport-audition">
          <button onClick={sourceTrack.retryPlayback}>重试试听</button>
        </div>}
        {!sourceTrack && <div className="transport-audition" aria-label="试听比较">
          <button disabled={!first || !ready} onClick={() => preview("original")}>试听原音</button>
          <button disabled={!first || !ready || !playback.hasEditedAudio} onClick={() => preview("edited")}>试听剪后</button>
        </div>}
        {!followPlayback && playbackCue && <button type="button" className="transport-follow" onClick={playback.resumeFollowing}>
          <LocateFixed size={13} aria-hidden />回到播放位置</button>}
        {waveActions && sourceTrack?.sequenceOnly && <WaveEditTools actions={waveActions} source={sourceTrack} onSetPoint={setWavePoint} />}
        <div className="transport-navigation">
          {waveformLoading && <span className="transport-waveform-status" role="status">正在读取波形…</span>}
          <div ref={setZoomHost} className="transport-zoom-host" />
          <button type="button" className="editor-wave-button" aria-expanded={showWave} onClick={toggleWave}>
            <AudioLines size={15} aria-hidden /> {showWave ? "折叠波形" : "展开波形"}
          </button>
        </div>
      </div>
      <div className="editor-timeline-scroll">
        {waveActions && sourceTrack && !sourceTrack.sequenceOnly && <WaveEditTools actions={waveActions} source={sourceTrack} onSetPoint={setWavePoint} />}
        <WorkspaceTimeline zoomHost={zoomHost} sequence={sequenceTimeline} draggedAsset={draggedAsset} range={waveActions?.range}
          onDeleteRange={waveActions?.busy ? undefined : waveActions?.remove}
          onRange={waveActions ? (range) => {
            if (range && sequenceTimeline) dismissSelection();
            waveActions.select(range);
          } : undefined} tracks={playback.tracks} duration={total} cursor={currentPosition} levels={levels}
          expanded={showWave} auditioning={playback.auditioning} onSetPrimary={setPrimary}
          onSelect={playback.selectTrack} onSolo={playback.soloTrack} onSeek={playback.seek} />
      </div>
    </div>
  );
}
