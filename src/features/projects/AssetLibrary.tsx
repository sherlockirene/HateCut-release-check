import { speechTrackState } from "../manuscript/speech/speechTrackState";
import type { SpeechJob, SpeechAction } from "../manuscript/speech/useSpeechJobs";
import { type DragEvent } from "react";
import { Captions, ChevronRight, FileAudio, GripVertical, Headphones, MoreHorizontal, Pause, Play, Plus } from "lucide-react";
import { clockLabel, type SequenceTimeline } from "../timeline/WorkspaceTimeline";
import { fileName, trackName, type MediaAsset } from "../../shared/multitrack";
import { assetDragToken, assetDragType, type AssetDrag } from "../../shared/mainSequence";

export type AssetLibrarySource = {
  assets: MediaAsset[]; selected?: string; busy: boolean;
  choose(id: string): void; add(): void; setPrimary?: () => void;
  audition?: {
    assetId: string;
    stream: number;
    url?: string;
    error?: string;
  };
  preview?(asset: MediaAsset, stream: number): void;
  importSubtitle?(asset: MediaAsset, stream: number): void;
  speechJobs?: SpeechJob[];
  speechControl?(assetId: string, stream: number, op: SpeechAction): void | Promise<void>;
};

export function AssetLibrary({ sourceLibrary, sequenceOnly, sequenceTimeline, currentPosition, onDrag }: {
  sourceLibrary: AssetLibrarySource;
  sequenceOnly?: boolean;
  sequenceTimeline?: Pick<SequenceTimeline, "disabled" | "sampleRate" | "insert">;
  currentPosition: number;
  onDrag(asset: AssetDrag): void;
}) {
  function startAssetDrag(event: DragEvent, target: AssetDrag) {
    const token = assetDragToken(target);
    event.dataTransfer.setData(assetDragType, token);
    event.dataTransfer.setData("text/plain", token);
    event.dataTransfer.effectAllowed = "copy";
    onDrag(target);
  }
  return <>
    <div className="asset-heading"><span>项目媒体</span>
      <button disabled={sourceLibrary.busy} onClick={sourceLibrary.add} aria-label="添加素材或项目" title="添加素材或项目"><Plus size={17} /></button>
    </div>
    <ul className="asset-list" aria-label="素材列表">
      {sourceLibrary.assets.map((asset) => <li key={asset.id}>
        {sequenceOnly ? <details className="library-asset">
          <summary draggable={Boolean(asset.media.durationUs) && !sourceLibrary.busy}
            title="拖动文件名可插入整组音轨"
            onDragStart={(event) => startAssetDrag(event, { asset })}>
            <ChevronRight size={13} aria-hidden="true" className="library-disclosure" />
            <FileAudio size={16} aria-hidden="true" />
            <span><strong>{fileName(asset.path)}</strong><small>{asset.media.tracks.length} 轨
              {asset.media.durationUs != null && `　${clockLabel(asset.media.durationUs / 1_000_000).split(".")[0]}`}</small></span>
          </summary>
          <div className="library-asset-tracks">
            {asset.media.tracks.map((item) => {
              const name = trackName(item);
              const imported = asset.alignedStreams.includes(item.streamIndex);
              const speech = sourceLibrary.speechJobs?.find((job) => job.assetId === asset.id && job.stream === item.streamIndex);
              const { paused: pausedSpeech, pausing, active: pendingSpeech } = speechTrackState(speech);
              const punctuating = speech?.runningKind === "punctuate" ||
                Boolean(speech?.punctuation?.queued && !speech.runningKind && !speech.transcribePending && !speech.alignment?.queued);
              const trackActivity = pausedSpeech ? pausing ? "正在暂停" : "已暂停"
                : pendingSpeech ? (punctuating ? "补标点中" : (speech?.runningKind === "annotate" || speech?.emotions?.queued && !speech?.runningKind && !speech.transcribePending) ? "分析情绪中" : speech?.runningKind === "transcribe" || !speech?.runningKind && speech?.transcribePending ? "转写中" : "对齐中")
                : speech?.failed ? "部分失败" : speech?.review ? "待核对" : imported ? "有字幕" : "无字幕";
              return <div key={item.streamIndex} className="library-track-row">
                <button type="button" className="library-track-drag"
                  draggable={Boolean(asset.media.durationUs) && !sourceLibrary.busy}
                  onDragStart={(event) => startAssetDrag(event, { asset, stream: item.streamIndex })}
                  onClick={() => sourceLibrary.preview?.(asset, item.streamIndex)}
                  aria-label={`预听 ${name}`} title="拖动轨名只插入这一轨，点击预听">
                  <GripVertical size={12} aria-hidden="true" />
                  <span>{name}</span><Headphones size={13} aria-hidden="true" />
                </button>
                <small className="library-track-status" data-active={pendingSpeech && !speech?.failed || undefined}
                  data-warning={Boolean(!pendingSpeech && !pausedSpeech && (speech?.failed || speech?.review)) || undefined}
                  role={speech ? "status" : undefined}>{trackActivity}</small>
                <div className="library-track-controls">
                  {(pendingSpeech || pausedSpeech) && sourceLibrary.speechControl && <button type="button" className="library-track-action"
                    aria-label={`${pausedSpeech ? "继续" : "暂停"} ${name} 的语音处理`}
                    title={pausedSpeech ? "继续处理" : "暂停处理"} disabled={pausing}
                    onClick={() => void sourceLibrary.speechControl?.(asset.id, item.streamIndex, pausedSpeech ? "resume" : "pause")}>
                    {pausedSpeech ? <Play size={12} aria-hidden="true" /> : <Pause size={12} aria-hidden="true" />}
                  </button>}
                  {(!imported || sourceLibrary.speechControl) && <details className="library-track-menu">
                      <summary aria-label={`${name} 的轨道操作`} title="轨道操作"><MoreHorizontal size={16} aria-hidden="true" /></summary>
                      <div className="library-track-actions">
                        {!imported && <button type="button" className="library-add-subtitle"
                          disabled={!sourceLibrary.importSubtitle || sourceLibrary.busy}
                          onClick={() => sourceLibrary.importSubtitle?.(asset, item.streamIndex)}
                          aria-label={`给 ${name} 添加字幕`}>
                          <Captions size={14} aria-hidden="true" /> 添加字幕
                        </button>}
                        {sourceLibrary.speechControl && !speech && <button type="button"
                          onClick={() => void sourceLibrary.speechControl?.(asset.id, item.streamIndex, "enqueue")}>{imported ? "字级对齐" : "转写"}</button>}
                        {sourceLibrary.speechControl && !!speech?.failed && <button type="button"
                          onClick={() => void sourceLibrary.speechControl?.(asset.id, item.streamIndex, "retry_failed")}>重试失败片段</button>}
                        {imported && sourceLibrary.speechControl && !pendingSpeech && !speech?.emotions?.done &&
                          <button type="button" onClick={() => sourceLibrary.speechControl?.(asset.id, item.streamIndex, "annotate")}>分析情绪</button>}
                        {imported && sourceLibrary.speechControl &&
                          <button type="button" disabled={Boolean(speech?.punctuation?.queued || speech?.punctuation?.running)}
                            onClick={() => sourceLibrary.speechControl?.(asset.id, item.streamIndex, "punctuate")}>补标点</button>}
                      </div>
                    </details>}
                </div>
              </div>;
            })}
            {sourceLibrary.audition?.assetId === asset.id && (sourceLibrary.audition.url
              ? <audio controls autoPlay src={sourceLibrary.audition.url} aria-label="源轨试听" />
              : <small role={sourceLibrary.audition.error ? "alert" : "status"}>{sourceLibrary.audition.error || "正在准备试听…"}</small>)}
            <button disabled={!sequenceTimeline || sequenceTimeline.disabled || !asset.media.durationUs}
              onClick={() => sequenceTimeline?.insert(asset.id, Math.round(currentPosition * sequenceTimeline.sampleRate))}>
              <Plus size={13} aria-hidden="true" /> 插入到播放头
            </button>
          </div>
        </details> : <button aria-current={sourceLibrary.selected === asset.id ? "true" : undefined} onClick={() => sourceLibrary.choose(asset.id)}>
          <FileAudio size={16} aria-hidden="true" />
          <span><strong>{fileName(asset.path)}</strong><small>{asset.media.tracks.length} 轨　{asset.media.durationUs === null ? "" : clockLabel(asset.media.durationUs / 1_000_000).split(".")[0]}</small></span>
        </button>}
      </li>)}
    </ul>
    {!sourceLibrary.assets.length && <p className="sidebar-empty">添加录音或打开已有项目。</p>}
  </>;
}
