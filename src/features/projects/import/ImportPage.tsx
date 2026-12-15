import { productName } from "../../../shared/product";
import productIcon from "../../../../src-tauri/icons/128x128.png";
import { useEffect, useId, useLayoutEffect, useRef, useState, type DragEvent } from "react";
import {
  chooseProjectImportMedia, chooseProjectImportSubtitle, listenForProjectImportDrop, probeProjectMedia,
} from "../../../platform/nativeProjectImport";
import { ArrowLeft, AudioLines, FileAudio, Folder, Info, Plus, X } from "lucide-react";
import { projectError } from "../projectError";
import { readLocalMedia, type ImportedMedia } from "./importMedia";
import { fileLabel, matchSidecar, mediaExtensions, projectName, subtitleExtensions } from "../projectFiles";
import type { MediaAsset } from "../../../shared/multitrack";
import type { ImportItem } from "../../../platform/nativeProjects";
import "./ImportPage.css";
import "./NewProjectSheet.css";

type Input = ImportItem & { media?: MediaAsset["media"]; issue?: string; manualSubtitle?: boolean };
type Props = {
  append?: boolean;
  initialPaths?: string[];
  onBack?: () => void;
  onSubmit?: (name: string, items: ImportItem[], place: boolean, retainPlayback?: boolean, cacheBudgetMib?: number) => Promise<void>;
  onImport?: (media: ImportedMedia, audio: File, text?: File) => Promise<void> | void;
  onImportProject?: () => Promise<void>;
};

export function useDroppedPaths(receive: (paths: string[]) => void, enabled = true, onDrag?: (active: boolean) => void) {
  const handler = useRef(receive);
  handler.current = receive;
  useEffect(() => {
    if (!enabled) return;
    let active = true;
    const subscription = listenForProjectImportDrop((payload) => {
      if (!active) return;
      onDrag?.(payload.type === "enter" || payload.type === "over");
      if (payload.type === "drop") handler.current(payload.paths);
    });
    if (subscription) return () => { active = false; void subscription.then((unlisten) => unlisten(), () => {}); };
  }, [enabled, onDrag]);
}

const budgetOptions = [512, 1024, 2048, 4096, 8192, 16384];

export function cacheEstimate(inputs: readonly Partial<Pick<Input, "input" | "media">>[]) {
  if (!inputs.length) return "添加素材后估算";
  let primary = 0;
  let all = 0;
  const sources = new Set<string>();
  for (const { input, media } of inputs) {
    if (input && sources.has(input)) continue;
    if (input) sources.add(input);
    if (!media) return "正在估算…";
    if (!media.durationUs || media.durationUs < 0 || !media.tracks.length) return "时长未知，无法估算";
    // Every distinct stream spans the asset clock (including silent padding).
    // One primary stream per source is a reference, not an alternative fill mode.
    const bytes = Math.round(media.durationUs * 48_000 / 1_000_000) * 8;
    primary += bytes;
    all += bytes * new Set(media.tracks.map(t => t.streamIndex)).size;
  }
  const gb = all >= 1e9 && primary >= 1e8;
  const amount = (n: number) => gb ? (n / 1e9).toFixed(1) : String(Math.max(1, Math.round(n / 1e6)));
  const low = amount(primary), high = amount(all);
  return `约 ${low === high ? low : low + "–" + high} ${gb ? "GB" : "MB"}`;
}

const extension = (path: string) => path.split(".").pop()?.toLowerCase() ?? "";
const formatTime = (us: number) => {
  const seconds = Math.floor(us / 1_000_000);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
};

export default function ImportPage({ append, initialPaths, onBack, onSubmit, onImport, onImportProject }: Props) {
  const creating = Boolean(onSubmit && !append);
  const sheet = useRef<HTMLDialogElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const [name, setName] = useState<string>();
  const [dragging, setDragging] = useState(false);
  const [picking, setPicking] = useState(false);
  const [inputs, setInputs] = useState<Input[]>([]);
  const [sidecars, setSidecars] = useState<string[]>([]);
  const [browserAudio, setBrowserAudio] = useState<File>();
  const [browserSubtitle, setBrowserSubtitle] = useState<File>();
  const [place, setPlace] = useState(!append);
  const [retain, setRetain] = useState(false);
  const [cacheBudgetMib, setCacheBudgetMib] = useState(2048);
  const cacheHelp = useId();
  const estimate = creating && retain ? cacheEstimate(inputs) : "";
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const audioPicker = useRef<HTMLInputElement>(null);
  const subtitlePicker = useRef<HTMLInputElement>(null);
  const initial = useRef(false);

  const locked = busy || picking;
  useLayoutEffect(() => {
    const dialog = sheet.current;
    if (!dialog) return;
    dialog.showModal();
    nameInput.current?.focus({ preventScroll: true });
    return () => dialog.close();
  }, [creating]);

  // A cancelled native picker can leave focus on the webview instead of the form.
  useLayoutEffect(() => {
    if (!locked && sheet.current && !sheet.current.contains(document.activeElement)) {
      nameInput.current?.focus({ preventScroll: true });
    }
  }, [locked]);

  function addPaths(paths: string[]) {
    if (busy) return;
    const added = [...new Set(paths.filter((path) => mediaExtensions.includes(extension(path))))];
    const text = paths.filter((path) => subtitleExtensions.includes(extension(path)));
    setError(added.length || text.length ? "" : "请选择音频、包含音轨的视频，或 SRT / TXT 文稿。");
    if (text.length) setSidecars((known) => [...new Set([...known, ...text])]);
    setInputs((known) => [...known, ...added.filter((path) => !known.some((item) => item.input === path)).map((input) => ({ input }))]);
    for (const input of added) {
      void probeProjectMedia(input).then((media) => {
        setInputs((known) => known.map((item) => item.input === input ? { ...item, media, issue: undefined } : item));
      }, (failure) => {
        setInputs((known) => known.map((item) => item.input === input ? { ...item, issue: projectError(failure) } : item));
      });
    }
  }

  useDroppedPaths(paths => { if (!locked) addPaths(paths); }, true, creating ? setDragging : undefined);
  useEffect(() => {
    if (initial.current || !initialPaths?.length) return;
    initial.current = true;
    addPaths(initialPaths);
  }, [initialPaths]);

  async function choose() {
    if (!onSubmit) { audioPicker.current?.click(); return; }
    if (creating) setPicking(true);
    try {
      const picked = await chooseProjectImportMedia([...mediaExtensions, ...subtitleExtensions]);
      if (picked?.length) addPaths(picked);
    } catch (failure) { setError(projectError(failure)); }
    finally { if (creating) setPicking(false); }
  }

  async function chooseSubtitle(input: string) {
    if (creating) setPicking(true);
    try {
      const subtitle = await chooseProjectImportSubtitle(subtitleExtensions);
      if (subtitle) setInputs((known) => known.map((item) => item.input === input ? { ...item, subtitle, manualSubtitle: true } : item));
    } catch (failure) { setError(projectError(failure)); }
    finally { if (creating) setPicking(false); }
  }

  function drop(event: DragEvent) {
    event.preventDefault();
    if (onSubmit || busy) return;
    const files = Array.from(event.dataTransfer.files);
    setBrowserAudio(files.find((file) => mediaExtensions.includes(extension(file.name))));
    setBrowserSubtitle(files.find((file) => subtitleExtensions.includes(extension(file.name))));
  }

  const suggestedName = inputs[0] ? projectName(inputs[0].input) : "";
  const effectiveName = name?.trim() || suggestedName;
  const subtitleFor = (item: Input) => item.manualSubtitle ? item.subtitle : matchSidecar(item.input, sidecars);
  const available = onSubmit ? (append ? inputs.length > 0 : Boolean(effectiveName)) && inputs.every((item) => item.media && !item.issue) : Boolean(browserAudio);
  async function submit() {
    if (!available || locked) return;
    setBusy(true);
    setError("");
    try {
      if (onSubmit) await onSubmit(effectiveName, inputs.map((item) => ({ input: item.input, subtitle: subtitleFor(item), stream: item.stream })), place, creating && retain, creating ? cacheBudgetMib : undefined);
      else if (browserAudio) await onImport?.(await readLocalMedia(browserAudio, browserSubtitle), browserAudio, browserSubtitle);
    } catch (failure) { setError(projectError(failure)); }
    finally { setBusy(false); }
  }

  const mediaList = inputs.length > 0 && <ul className="import-media-list" aria-label="已选素材">
    {inputs.map((item) => {
      const subtitle = subtitleFor(item);
      return <li key={item.input} data-error={item.issue ? true : undefined}>
        <FileAudio size={19} aria-hidden="true" />
        <div className="import-item"><strong title={item.input}>{fileLabel(item.input)}</strong>
          <small>{item.issue ?? (item.media ? [item.media.durationUs != null ? formatTime(item.media.durationUs) : undefined, `${item.media.tracks.length} 条音轨`].filter(Boolean).join(" · ") : "正在读取素材…")}</small>
        </div>
        {subtitle && <select aria-label={`${fileLabel(item.input)} 的字幕音轨`} disabled={locked} value={item.stream ?? item.media?.primaryStreamIndex ?? ""}
          onChange={(event) => setInputs((known) => known.map((value) => value.input === item.input ? { ...value, stream: Number(event.target.value) } : value))}>
          {item.media?.tracks.map((track) => <option key={track.streamIndex} value={track.streamIndex}>{track.title || `音轨 ${track.streamIndex + 1}`}</option>)}
        </select>}
        <button type="button" className="material-secondary import-sidecar" aria-label={creating ? `${fileLabel(item.input)} 的字幕：${subtitle ? fileLabel(subtitle) : "添加 SRT / TXT"}` : undefined} title={subtitle} disabled={locked} onClick={() => void chooseSubtitle(item.input)}>
          {subtitle ? fileLabel(subtitle) : "添加 SRT / TXT"}
        </button>
        {subtitle && <button type="button" className="project-icon" aria-label="解除字幕配对" disabled={locked} onClick={() => setInputs((known) => known.map((value) => value.input === item.input ? { ...value, manualSubtitle: true, subtitle: undefined } : value))}>−</button>}
        <button type="button" className="project-icon" aria-label={`移除 ${fileLabel(item.input)}`} disabled={locked} onClick={() => setInputs((known) => known.filter(({ input }) => input !== item.input))}><X size={16} /></button>
      </li>;
    })}
  </ul>;
  const messages = <>
    {sidecars.some((path) => !inputs.some((item) => subtitleFor(item) === path)) && <p className="import-note">有未配对的字幕。请在对应素材行手动选择。</p>}
    {error && <p role="alert" className="import-error">{error}</p>}
  </>;
  const placeOption = onSubmit && inputs.length > 0 && <label className="import-insert"><input type="checkbox" checked={place} disabled={locked} onChange={(event) => setPlace(event.target.checked)} />加入主序列</label>;

  if (creating) return <dialog ref={sheet} className="new-project-sheet" aria-label="新建项目"
    onCancel={event => { event.preventDefault(); if (!locked) onBack?.(); }}>
    <form onSubmit={event => { event.preventDefault(); void submit(); }} aria-busy={locked}>
      <header>
        <h1>新建项目</h1>
        <label className="new-project-name">项目名称
          <input ref={nameInput} value={name ?? suggestedName} placeholder={suggestedName || "输入项目名称"}
            disabled={locked} onChange={event => setName(event.target.value)}
            onBlur={() => { if (!name?.trim()) setName(undefined); }} />
        </label>
        <p className="new-project-location"><Folder size={14} aria-hidden />下一步选择保存位置，自动创建同名文件夹。</p>
      </header>
      <section className="new-project-media" aria-label="项目素材" data-dragging={dragging && !locked}>
        {inputs.length ? <>
          <div className="new-project-add">
            <span aria-live="polite">素材 · {inputs.length}</span>
            <button type="button" disabled={locked} onClick={() => void choose()}><Plus size={15} aria-hidden />继续添加</button>
          </div>
          {mediaList}
        </> : <div className="new-project-drop">
          <AudioLines size={34} strokeWidth={1.7} aria-hidden />
          <strong>拖入音频或视频</strong>
          <span>也可以稍后添加</span>
          <button type="button" disabled={locked} onClick={() => void choose()}>选择素材…</button>
        </div>}
      </section>
      <footer>
        {messages}
        <div className="new-project-retain">
          <div className="new-project-cache-row">
            <button type="button" className="new-project-cache-switch" role="switch"
              aria-label="保留全部播放缓存" aria-checked={retain} aria-describedby={cacheHelp}
              disabled={locked} onClick={() => setRetain(value => !value)}>
              <span>按需缓存</span>
              <span className="new-project-switch-track" aria-hidden />
              <span>保留全部</span>
              <Info size={14} aria-hidden />
            </button>
            {retain ? <span className="new-project-cache-estimate" aria-live="polite">
              {estimate.replace(/^约 /, "预计 ")}
            </span> : <select aria-label="按需缓存上限" aria-describedby={cacheHelp}
              disabled={locked} value={cacheBudgetMib} onChange={event => setCacheBudgetMib(Number(event.target.value))}>
              {budgetOptions.map(mib => <option key={mib} value={mib}>{mib === 512 ? "512 MiB" : `${mib / 1024} GiB`}</option>)}
            </select>}
            <span id={cacheHelp} role="tooltip">{retain
              ? `适合长音频频繁跳听、反复精剪。后台补齐全部音轨后，跨段试听可直接用缓存。首次准备需要时间，也更占磁盘${estimate.includes("–") ? "，完成后占用接近区间上限" : ""}。`
              : "更省磁盘，适合空间有限、按顺序剪或偶尔跳听。旧片段的缓存可能被回收，跳到未缓存处要重新准备。档位只管播放分块，不是项目总占用。"}</span>
          </div>
        </div>
        <div className="new-project-actions">
          {placeOption}
          <button type="button" disabled={locked} onClick={onBack}>取消</button>
          <button type="submit" disabled={!available || locked}>{busy ? "正在处理…" : "创建项目…"}</button>
        </div>
      </footer>
    </form>
  </dialog>;

  const content = <section className="import-workspace" aria-label={append ? "导入素材" : "新建项目"}>
    <header className="project-panel-heading">
      <h1>{append ? "导入素材" : "新建项目"}</h1>
      {append && <button type="button" className="project-icon" aria-label="关闭导入" disabled={busy} onClick={onBack}><X size={19} /></button>}
    </header>
    <div className="media-drop-area" onDragOver={(event) => event.preventDefault()} onDrop={drop}>
      <AudioLines size={20} aria-hidden="true" />
      <span>{inputs.length ? "继续添加录音或文稿" : "拖入音频、视频或字幕"}</span>
      <button className="material-secondary" disabled={busy} onClick={() => void choose()}><Plus size={14} />选择素材</button>
      <input ref={audioPicker} type="file" accept="audio/*,.mkv" hidden aria-label="选择音频" onChange={(event) => setBrowserAudio(event.target.files?.[0])} />
    </div>
    {mediaList}
    {!onSubmit && browserAudio && <div className="browser-import-file"><span>{browserAudio.name}</span>
      <input ref={subtitlePicker} hidden type="file" accept=".srt,.txt" onChange={(e) => setBrowserSubtitle(e.target.files?.[0])} />
      <button className="material-secondary" disabled={busy} onClick={() => subtitlePicker.current?.click()}>{browserSubtitle?.name ?? "添加 SRT / TXT"}</button>
    </div>}
    {messages}
    <footer className="import-footer">
      {onImportProject && <button className="material-remove" disabled={busy} onClick={async () => {
        setError(""); setBusy(true);
        try { await onImportProject(); } catch (failure) { setError(projectError(failure)); }
        finally { setBusy(false); }
      }}>从项目导入…</button>}
      {placeOption}
      <button className="import-primary" disabled={!available || busy} onClick={() => void submit()}>{busy ? "正在处理…" : append ? "导入素材" : "创建项目"}</button>
    </footer>
  </section>;
  if (append) return <div className="import-overlay" role="dialog" aria-modal="true" aria-label="导入素材">{content}</div>;
  return <div className="import-screen">
    <header className="titlebar"><div className="brand"><img className="brand-mark" alt="" draggable={false} src={productIcon} />{productName}</div>
      {onBack && <button className="material-secondary" disabled={busy} onClick={onBack}><ArrowLeft size={14} />项目</button>}
    </header>
    <main className="import-main">{content}</main>
  </div>;
}
