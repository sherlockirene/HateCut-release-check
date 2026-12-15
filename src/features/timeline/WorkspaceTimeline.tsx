import { useEffect, useRef, useState, type CSSProperties, type DragEvent } from "react";
import { AudioLines, Headphones, Minus, Plus } from "lucide-react";
import { Group, Panel, Separator } from "react-resizable-panels";
import { createPortal } from "react-dom";
import WaveSurfer from "wavesurfer.js";
import { fileName, trackName, type SourceTrack, type WaveRange } from "../../shared/multitrack";

import { assetDragToken, assetDragType, timelineInsertion, type AssetDrag, type MainTimelineRow } from "../../shared/mainSequence";

import { maxZoom, rulerTicks, zoomStep } from "./timelineGestures";
import { useTimelineGestures } from "./useTimelineGestures";

export type SequenceTimeline = {
  sampleRate: number;
  sampleCount: number;
  rows: MainTimelineRow[];
  boundaries: number[];
  words: readonly { startFrame: number; endFrame: number }[];
  disabled: boolean;
  insert(assetId: string, frame: number, stream?: number): void;
};

function Waveform({ levels, length, active }: { levels: readonly number[]; length: number; active: boolean }) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!host.current || !levels.length || !length) return;
    const surface = host.current;
    let color = getComputedStyle(surface).color;
    let height = surface.clientHeight;
    const wave = WaveSurfer.create({
      container: surface, peaks: [Float32Array.from(levels)], duration: length,
      height, cursorWidth: 0,
      waveColor: color, progressColor: color,
      interact: false, hideScrollbar: true,
    });
    const theme = new MutationObserver(() => {
      const next = getComputedStyle(surface).color;
      if (next === color) return;
      color = next;
      wave.setOptions({ waveColor: color, progressColor: color });
    });
    theme.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
    let resizeTimer: number | undefined;
    const resize = new ResizeObserver(() => {
      window.clearTimeout(resizeTimer);
      if (surface.clientHeight === height) return;
      resizeTimer = window.setTimeout(() => {
        height = surface.clientHeight;
        wave.setOptions({ height });
      }, 80);
    });
    resize.observe(surface);
    return () => {
      window.clearTimeout(resizeTimer);
      resize.disconnect();
      theme.disconnect();
      wave.destroy();
    };
  }, [levels, length, active]);
  return <div ref={host} className="timeline-signal" data-active={active} aria-hidden="true" />;
}

export function clockLabel(seconds: number) {
  const value = Math.max(0, seconds);
  const hours = Math.floor(value / 3600);
  const minutes = Math.floor((value % 3600) / 60);
  return `${hours ? `${String(hours).padStart(2, "0")}:` : ""}${String(minutes).padStart(2, "0")}:${(value % 60).toFixed(3).padStart(6, "0")}`;
}

type Props = {
  zoomHost?: HTMLElement | null;
  tracks?: SourceTrack;
  duration: number;
  cursor: number;
  levels: readonly number[];
  expanded: boolean;
  auditioning: boolean;
  onSelect(stream: number): void;
  onSolo(stream: number): void;
  onSeek(position: number): void;
  onSetPrimary?: () => void;
  range?: WaveRange;
  onRange?: (range?: WaveRange) => void;
  sequence?: SequenceTimeline;
  draggedAsset?: AssetDrag;
  onDeleteRange?: () => void;
};

export default function WorkspaceTimeline({ tracks, duration, cursor, levels, expanded, auditioning, onSelect, onSolo, onSeek, onSetPrimary, range, onRange, sequence, draggedAsset, onDeleteRange, zoomHost }: Props) {
  const { viewport, canvas, position, seekPreview, rangePreview, zoom, changeZoom, visibleWindow, slider, cancel } =
    useTimelineGestures(duration, cursor, expanded, onSeek, onRange);
  const shownRange = rangePreview ?? range;
  const ticks = rulerTicks(duration, visibleWindow.width * zoom, visibleWindow.scroll, visibleWindow.width);
  const preciseTicks = ticks.some((tick) => tick % 1 !== 0);
  const sliderValues = {
    min: 0, max: duration || 1, step: 0.001, value: position * duration, disabled: !duration,
    "aria-valuetext": clockLabel(position * duration),
  };
  const selection = shownRange && duration > 0 && <div className="wave-selection" aria-hidden="true"
    style={{ left: `${100 * shownRange.start / duration}%`, width: `${100 * (shownRange.end - shownRange.start) / duration}%` }} />;
  const [pendingDrop, setPendingDrop] = useState<ReturnType<typeof timelineInsertion>>();
  useEffect(() => { if (!draggedAsset) setPendingDrop(undefined); }, [draggedAsset]);
  const insertion = draggedAsset && pendingDrop;
  const insertedFrames = sequence ? Math.round((draggedAsset?.asset.media.durationUs ?? 0) * sequence.sampleRate / 1_000_000) : 0;
  const framePercent = (frame: number) => sequence?.sampleCount ? frame * 100 / sequence.sampleCount : 0;

  function dropAt(event: DragEvent<HTMLElement>, apply: boolean) {
    if (!sequence || sequence.disabled || !draggedAsset || !insertedFrames ||
        !Array.from(event.dataTransfer.types).some((type) => type === assetDragType || type === "text/plain")) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
    const rect = canvas.current?.getBoundingClientRect();
    if (!rect) return;
    const hit = timelineInsertion(event.clientX - rect.left, rect.width, sequence.sampleCount,
      sequence.boundaries, sequence.words, event.altKey);
    if (apply) {
      setPendingDrop(undefined);
      const token = event.dataTransfer.getData(assetDragType) || event.dataTransfer.getData("text/plain");
      if (token === assetDragToken(draggedAsset)) sequence.insert(draggedAsset.asset.id, hit.frame, draggedAsset.stream);
    } else {
      setPendingDrop((current) => current?.frame === hit.frame && current.snapped === hit.snapped && current.risk === hit.risk ? current : hit);
    }
  }

  const showTrackSource = new Set(sequence?.rows.flatMap((row) => row.asset ? [row.asset] : [])).size > 1;
  const rows = tracks?.tracks.length ? tracks.tracks : [{ streamIndex: 0, title: "主轨", startUs: null, durationUs: null }];
  const trackCount = expanded ? (sequence?.rows.length ?? rows.length) : 1;
  const layoutStyle = {
    "--track-count": Math.max(1, trackCount),
    "--track-scrollbar": `${visibleWindow.scrollbar}px`,
  } as CSSProperties;
  const zoomControls = expanded && <div className="timeline-zoom" role="group" aria-label="时间线缩放">
    <button type="button" disabled={zoom === 1} onClick={() => changeZoom(1 / zoomStep)}
      aria-label="缩小时间线" title="缩小时间线（−）"><Minus size={14} /></button>
    <span>{Math.round(zoom * 100) / 100}×</span>
    <button type="button" disabled={!duration || zoom === maxZoom} onClick={() => changeZoom(zoomStep)}
      aria-label="放大时间线" title="放大时间线（+）"><Plus size={14} /></button>
  </div>;

  return <section className={`track-board${sequence ? " is-sequence" : ""}${expanded ? " is-expanded" : ""}`} aria-label="音轨时间线" style={layoutStyle}
    onDragOver={(event) => dropAt(event, false)} onDrop={(event) => dropAt(event, true)}
    onDragLeave={(event) => {
      if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setPendingDrop(undefined);
    }}
    onKeyDown={(event) => {
      const zoomIn = event.key === "+" || event.key === "=";
      if (expanded && duration && !event.altKey && (zoomIn || event.key === "-")) {
        event.preventDefault();
        event.stopPropagation();
        changeZoom(zoomIn ? zoomStep : 1 / zoomStep);
      } else if (event.key === "Escape") {
        const cancelled = cancel();
        if (!cancelled && !range) return;
        event.preventDefault();
        event.stopPropagation();
        if (!cancelled) onRange?.(undefined);
      } else if (sequence && range && range.start < range.end && onDeleteRange && ["Delete", "Backspace"].includes(event.key)) {
        event.preventDefault();
        event.stopPropagation();
        onDeleteRange();
      }
    }}>
    <Group orientation="horizontal" className="track-layout">
      <Panel id="timeline-labels" defaultSize={150} minSize={88} maxSize="42%" groupResizeBehavior="preserve-pixel-size">
        <div className="track-heads">
          <div className="track-heading"><AudioLines size={14} aria-hidden="true" /> {sequence ? "主序列" : "轨道"}</div>
          {sequence ? sequence.rows.map((row) => <div key={row.id}
            className={`track-head sequence-head${expanded ? " expanded" : ""}${row.asset ? "" : " active"}`} title={row.asset}>
            <span>{row.label}</span>{row.asset && expanded && showTrackSource && <small>{row.asset}</small>}
          </div>) : rows.map((row) => {
            const active = row.streamIndex === (tracks?.track ?? 0);
            const name = trackName(row);
            return <div key={row.streamIndex} className={`track-head${active ? " active" : ""}${expanded ? " expanded" : ""}`}>
              <button type="button" className="track-name" aria-pressed={active} onClick={() => onSelect(row.streamIndex)}>
                {name}{tracks && row.streamIndex === tracks.primary && <small>主轨</small>}
              </button>
              {tracks && rows.length > 1 && <button type="button" className="track-solo" aria-pressed={active && auditioning}
                aria-label={`独听 ${name}`} title={`独听 ${name}`} onClick={() => onSolo(row.streamIndex)}>
                <Headphones size={15} aria-hidden="true" />
              </button>}
              {onSetPrimary && active && row.streamIndex !== tracks?.primary &&
                <button type="button" className="track-name set-primary" onClick={onSetPrimary} title="设为主轨">设主轨</button>}
            </div>;
          })}
        </div>
      </Panel>
      <Separator className="editor-divider vertical" aria-label="调整轨名列宽度" />
      <Panel id="timeline-audio" minSize="58%">
        <div ref={viewport} className="track-viewport">
          <div className="track-runway" ref={canvas} style={{ width: `${100 * zoom}%` }}>
            <div className="track-ruler">
              {ticks.map((tick) => <span key={tick} aria-hidden="true" style={{ left: `${100 * tick / duration}%` }}>
                {preciseTicks ? clockLabel(tick).slice(0, -2) : clockLabel(tick).split(".")[0]}
              </span>)}
              <input type="range" aria-label="时间尺播放头" title="拖动定位播放头" {...sliderValues}
                {...slider("seek")} onChange={(event) => onSeek(Number(event.currentTarget.value))} />
            </div>
            {tracks?.cache && duration > 0 && (
              <div className="track-cache-line" aria-label="音频缓存区间">
                {(["active", "ready"] as const).flatMap((state) =>
                  tracks.cache![state].map(({ start, end }, index) => (
                    <span className={`track-cache-segment ${state}`} key={`${state}-${index}`}
                      title={`${state === "active" ? "正在缓存" : "已缓存"} ${clockLabel(start)}–${clockLabel(end)}`}
                      style={{ left: `${100 * start / duration}%`, width: `${100 * (end - start) / duration}%` }} />
                  )),
                )}
              </div>
            )}
            {sequence ? sequence.rows.map((row) => <div key={row.id}
              className={`track-lane sequence-lane${expanded ? " expanded" : ""}${row.asset ? "" : " active"}`}
              data-sequence-lane={row.id}>
              {row.clips.flatMap((clip, index) => {
                const previous = row.clips[index - 1];
                const showName = expanded && !row.asset &&
                  (previous?.label !== clip.label || previous.endFrame !== clip.startFrame);
                const pieces = insertion ? [
                  { start: clip.startFrame, end: Math.min(insertion.frame, clip.endFrame), offset: 0 },
                  { start: Math.max(insertion.frame, clip.startFrame), end: clip.endFrame, offset: insertedFrames },
                ] : [{ start: clip.startFrame, end: clip.endFrame, offset: 0 }];
                return pieces.filter(({start,end}) => start < end).map(({start,end,offset}) =>
                  <span className="sequence-clip" key={`${clip.id}:${start}`} data-clip-id={clip.id}
                    title={`${clip.label} · ${clockLabel(start / sequence.sampleRate)}`}
                    style={{left: `${framePercent(start + offset)}%`, width: `${framePercent(end - start)}%`}}>
                    {showName && <span>{clip.label}</span>}
                  </span>);
              })}
              {(expanded || !row.asset) && !insertion && row.peaks.length > 0 &&
                <Waveform levels={row.peaks} length={duration} active={!row.asset} />}
              {selection}
              {row.id === "output" && !duration && <span className="sequence-empty">从素材库拖入素材</span>}
              <input type="range" aria-label={row.asset ? `定位 ${row.asset} ${row.label}` : "定位成片"}
                title={onRange ? "拖动选择成片区间" : "拖动定位播放头"} data-range={Boolean(onRange)} {...sliderValues}
                {...slider(onRange ? "range" : "seek")} onChange={(event) => onSeek(Number(event.currentTarget.value))} />
            </div>) : rows.map((row) => {
              const active = row.streamIndex === (tracks?.track ?? 0);
              const signal = tracks?.waveforms?.[row.streamIndex] ?? (active ? levels : []);
              return <div key={row.streamIndex} className={`track-lane${active ? " active" : ""}${expanded ? " expanded" : ""}`}>
                {(expanded || active) && signal.length > 0 && <Waveform levels={signal} length={duration} active={active} />}
                {selection}
                {(expanded || tracks) && <input type="range" aria-label={`定位到音频时间 ${trackName(row)}`}
                  title={onRange ? "拖动选择区间" : "拖动定位播放头"} data-range={Boolean(onRange)} {...sliderValues}
                  {...slider(onRange ? "range" : "seek")} onChange={(event) => onSeek(Number(event.currentTarget.value))} />}
              </div>;
            })}
            {insertion && draggedAsset && sequence && <div className={`sequence-drop${insertion.risk ? " risky" : ""}`}
              style={{ left: `${framePercent(insertion.frame)}%`, width: sequence.sampleCount ? `${framePercent(insertedFrames)}%` : "100%" }}>
              <span>{draggedAsset.stream === undefined
                ? `${fileName(draggedAsset.asset.path)}（${draggedAsset.asset.media.tracks.length} 轨）`
                : trackName(draggedAsset.asset.media.tracks.find((row) => row.streamIndex === draggedAsset.stream) ?? { streamIndex: draggedAsset.stream, title: null, startUs: null, durationUs: null })}
                {" · "}{clockLabel(insertion.frame / sequence.sampleRate)}
                {insertion.risk ? " · 句内插入" : insertion.snapped ? " · 已吸附" : ""}</span>
            </div>}
            <div className="timeline-cursor" aria-hidden="true" style={{ left: `${100 * position}%` }}>
              {seekPreview !== undefined && <span className="timeline-scrub-time">{clockLabel(seekPreview)}</span>}
            </div>
          </div>
        </div>
      </Panel>
    </Group>
    {zoomHost ? createPortal(zoomControls, zoomHost) : zoomControls}
  </section>;
}
