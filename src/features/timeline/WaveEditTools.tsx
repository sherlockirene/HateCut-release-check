import { useState } from "react";
import { ArrowLeftToLine, ArrowRightToLine } from "lucide-react";
import { trackName, type SourceTrack, type WaveActions, type WaveRange } from "../../shared/multitrack";
import { clockLabel } from "./WorkspaceTimeline";

export default function WaveEditTools({ actions, source, onSetPoint }: {
  actions: WaveActions;
  source: SourceTrack;
  onSetPoint(point: keyof WaveRange): void;
}) {
  const [open, setOpen] = useState(false);
  const [keep, setKeep] = useState<number[]>([]);
  const track = source.tracks.find((item) => item.streamIndex === source.track);
  const alternatives = source.tracks.filter((item) => item.streamIndex !== source.primary && item.streamIndex !== source.track);
  const range = actions.range;

  const valid = range && range.end > range.start;
  return <div className="wave-edit-tools">
    <div role="group" aria-label="波形选区编辑">
      <div className="wave-point-buttons">
        <button type="button" disabled={actions.busy || !source.duration} aria-keyshortcuts="I" title="设选区起点（I）"
          onClick={() => onSetPoint("start")}><ArrowLeftToLine size={13} aria-hidden />设选区起点<kbd>I</kbd></button>
        <button type="button" disabled={actions.busy || !source.duration} aria-keyshortcuts="O" title="设选区终点（O）"
          onClick={() => onSetPoint("end")}><ArrowRightToLine size={13} aria-hidden />设选区终点<kbd>O</kbd></button>
      </div>
      <button disabled={!valid || actions.busy} onClick={actions.remove}>{source.sequenceOnly ? "删除并合拢" : "波纹删除"}</button>
      {!source.sequenceOnly && <button disabled={!valid || !track || actions.busy} aria-expanded={open}
        onClick={() => { setKeep([]); setOpen(!open); }}>静音当前轨</button>}
      {valid && <output>{clockLabel(range.start)}–{clockLabel(range.end)}</output>}
    </div>
    {open && valid && track && <fieldset>
      <legend>静音 {trackName(track)}，保留选区时长</legend>
      {alternatives.length > 0 && <p>如果合并轨也包含这段声音，请勾选要用来替换合并轨的独立轨。</p>}
      {alternatives.map((item) => <label key={item.streamIndex}>
        <input type="checkbox" checked={keep.includes(item.streamIndex)}
          onChange={(event) => setKeep(event.currentTarget.checked
            ? [...keep, item.streamIndex] : keep.filter((id) => id !== item.streamIndex))} />
        {trackName(item)}
      </label>)}
      <button disabled={actions.busy} onClick={() => {
        actions.mute(track.streamIndex, keep); setOpen(false);
      }}>{keep.length ? "静音并替换合并轨" : "仅静音当前轨"}</button>
      <button onClick={() => setOpen(false)}>取消</button>
    </fieldset>}
  </div>;
}
