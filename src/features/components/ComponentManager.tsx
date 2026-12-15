import { useEffect, useRef, useState } from "react";
import {
  chooseComponentDirectory, readOrSelectNativeProfiles, requestComponent as request,
  type ComponentCatalog as State, type ComponentItem as Item, type ComponentId as Id, type NativeProfiles,
} from "../../platform/nativeComponents";
import { AudioLines, PackageOpen, Text, X, Cpu, ScanText, Activity, Captions, Trash2, ChevronDown } from "lucide-react";
import { formatCacheBytes } from "../projects/projectFiles";
import { NativeProfileControl } from "./NativeProfileControl";
import "./ComponentManager.css";

const options = {
  sensevoice: { name: "SenseVoiceSmall", icon: AudioLines, description: "语音识别与情绪 · INT8" },
  align: { name: "fa-zh", icon: ScanText, description: "逐字对齐" },
  vad: { name: "Silero VAD", icon: Activity, description: "语音检测 · v6" },
  punctuate: { name: "CT-Transformer", icon: Text, description: "智能标点 · INT8" },
  runtime: { name: "推理运行库", icon: Cpu, description: "所有模型共用" },
  media: { name: "完整 FFmpeg", icon: Captions, description: "扩展解码与 ffprobe" },
};
type Target = Id | "all";
const models: Id[] = ["runtime", "sensevoice", "align", "vad", "punctuate"];
const order = Object.keys(options) as Id[];
export const speechReady = (installed: Id[]) => models.slice(0, 4).every(id => installed.includes(id));

export function modelQueue(target: Target, installed: Id[]): Id[] {
  if (target === "all") {
    const missing = models.filter(id => !installed.includes(id));
    return missing.length ? missing : models;
  }
  if (target === "runtime" || target === "media" || installed.includes("runtime")) return [target];
  return ["runtime", target];
}

function provider(url: string) {
  if (url.startsWith("/")) return "本地目录";
  try {
    const { hostname, pathname } = new URL(url);
    if (hostname === "github.com" && pathname.startsWith("/k2-fsa/sherpa-onnx/")) return "sherpa-onnx";
    if (hostname === "raw.githubusercontent.com" && pathname.startsWith("/SYSTRAN/faster-whisper/")) return "faster-whisper";
    if (hostname === "github.com" && pathname.includes("/releases/download/")) return "GitHub Releases";
    return hostname;
  } catch { return "自定义源"; }
}

let selectedDirectory = "";
let prompted = false;

export default function ComponentManager({ onReady, suggest, onSubtitle }: {
  onReady?: () => void; suggest?: boolean; onSubtitle?: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [state, setState] = useState<State>();
  const [profiles, setProfiles] = useState<NativeProfiles>();
  const [switching, setSwitching] = useState(false);
  const profileSequence = useRef(0);
  const [profileError, setProfileError] = useState("");
  const [checking, setChecking] = useState(false);
  const sequence = useRef(0);
  const mounted = useRef(false);
  const [source, setSource] = useState(selectedDirectory);
  const [expanded, setExpanded] = useState<Id>();
  const [queued, setQueued] = useState<Id[]>([]);
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState<Id>();
  const [batch, setBatch] = useState<Id[]>([]);
  const [pausing, setPausing] = useState(false);
  const running = !!busy || batch.length > 0 || switching;
  const [confirm, setConfirm] = useState<Id>();
  const [error, setError] = useState("");
  const [paused, setPaused] = useState<Target>();

  const [choosing, setChoosing] = useState(false);
  const [plan, setPlan] = useState<Id>();
  const pendingResume = useRef(false);
  const ready = useRef(onReady);
  ready.current = onReady;

  function report(e: unknown) {
    const failure = e as { message?: string };
    setError(failure?.message || String(e));
  }
  async function refresh(input = source.trim()) {
    const token = ++sequence.current;
    setChecking(true);
    setError("");
    setNotice("");
    setPlan(undefined);
    setConfirm(undefined);
    try {
      const catalog = await request("catalog", "", input);
      if (token === sequence.current) setState(catalog);
    } catch (e) { if (token === sequence.current) report(e); }
    finally { if (token === sequence.current) setChecking(false); }
  }

  async function loadProfiles(id?: string) {
    const ticket = ++profileSequence.current;
    if (id) { setSwitching(true); setNotice(""); }
    setProfileError("");
    try {
      const next = await readOrSelectNativeProfiles(id);
      if (ticket !== profileSequence.current || !mounted.current) return;
      setProfiles(next);
      if (id) {
        setNotice("已切换，后续任务使用新后端");
        window.dispatchEvent(new Event("podcast-components-changed"));
      }
    } catch (failure) {
      if (ticket !== profileSequence.current || !mounted.current) return;
      setProfileError((failure as { message?: string })?.message || "无法核对本机推理后端，请重新检查。");
      if (id) {
        try {
          const next = await readOrSelectNativeProfiles();
          if (ticket === profileSequence.current) setProfiles(next);
        } catch { if (ticket === profileSequence.current) setProfiles(undefined); }
      }
    } finally { if (id && ticket === profileSequence.current) setSwitching(false); }
  }

  async function show(automatic = false) {
    if (running) { if (!ref.current?.open) ref.current?.showModal(); return; }
    try {
      const local = await request("list");
      if (!mounted.current || ref.current?.open) return;
      if (automatic && (prompted || local.override || (local.source === "" && !selectedDirectory) || speechReady(local.models.filter(i => i.installed).map(i => i.id)) ||
        document.querySelector('dialog[open], [role="alertdialog"]'))) return;
      if (automatic && local.hasSpeechPreference) {
        const available = await readOrSelectNativeProfiles();
        if (!mounted.current || ref.current?.open || available.current === "python" ||
          available.profiles.some(p => !p.managed && p.id === available.current)) return;
      }
      if (suggest) prompted = true;
      setState(local);
      setProfiles(undefined);
      if (!onReady && !automatic) void loadProfiles();
      ref.current?.showModal();
      setSource(selectedDirectory);
      void refresh(selectedDirectory);
    } catch (e) {
      if (!automatic) { ref.current?.showModal(); report(e); }
    }
  }

  useEffect(() => {
    mounted.current = true;
    if (suggest && !prompted && typeof window !== "undefined") void show(true);
    return () => { mounted.current = false; };
  }, [suggest]);

  async function pick() {
    setChoosing(true);
    try {
      const dir = await chooseComponentDirectory();
      if (dir) { selectedDirectory = dir; setSource(dir); void refresh(dir); }
      return dir;
    } catch (e) { report(e); } finally { setChoosing(false); }
  }
  const items: Item[] = order.map(id => state?.models.find(i => i.id === id) ?? { id, installed: false, bytes: 0 });
  const installed = items.filter(i => i.installed).map(i => i.id);
  const complete = models.every(id => installed.includes(id));
  const missing = modelQueue("all", installed);
  const canInstall = (ids: Id[]) => ids.every(id => items.find(i => i.id === id)?.available);
  const amount = items.reduce((sum, item) => sum + (missing.includes(item.id) ? item.available?.download ?? 0 : 0), 0);
  const disabled = running || choosing || checking;
  const needsRuntime = !installed.includes("runtime");
  const offline = state?.source?.startsWith("/");
  const noSource = state?.source === "";

  async function apply(target: Target, remove = false) {
    if (disabled) return;
    const queue: Id[] = remove && target !== "all" ? [target] : modelQueue(target, installed);
    const input = state?.source;
    if (!remove && !speechReady(installed)) pendingResume.current = true;
    let latest = state;
    let changed = false;
    setError("");
    setNotice("");
    setPlan(undefined);
    setConfirm(undefined);
    setPaused(undefined);
    function merge(snapshot: State) {
      setState(old => old && ({ ...old, models: old.models.map(item => ({
        ...item, ...snapshot.models.find(i => i.id === item.id),
      })) }));
    }
    function resume(snapshot: State) {
      if (!remove && !snapshot.override && mounted.current && pendingResume.current &&
        speechReady(snapshot.models.filter(item => item.installed).map(item => item.id))) {
        pendingResume.current = false;
        ready.current?.();
      }
    }
    try {
      if (target === "all" && !complete && !offline && input) {
        setBatch(queue);
        let active = true;
        let polling = false;
        const timer = window.setInterval(async () => {
          if (polling) return;
          polling = true;
          try {
            const snapshot = await request("list");
            if (active) { merge(snapshot); resume(snapshot); }
          } catch { /* The batch request reports persistent failures. */ }
          finally { polling = false; }
        }, 350);
        try {
          const snapshot = await request("setup", "", input);
          merge(snapshot);
          resume(snapshot);
          setNotice("所有模型已就绪");
        } catch (e) {
          if ((e as { code?: string })?.code === "COMPONENT_PAUSED") setPaused("all");
          throw e;
        } finally {
          active = false;
          window.clearInterval(timer);
          changed = true;
          try {
            const snapshot = await request("list");
            merge(snapshot);
            resume(snapshot);
          } catch { /* Keep the original batch error. */ }
        }
        return;
      }
      for (const [index, id] of queue.entries()) {
        setBusy(id);
        setQueued(queue.slice(index + 1));
        const item = items.find(i => i.id === id)!;
        const op = remove ? "remove" : !item.installed ? "install"
          : item.version === item.available?.version ? "repair" : "update";
        let active = true;
        let polling = false;
        const timer = window.setInterval(async () => {
          if (polling) return;
          polling = true;
          try {
            const snapshot = await request("list");
            if (active) merge(snapshot);
          } catch { /* The install request reports persistent failures. */ }
          finally { polling = false; }
        }, 350);
        try {
          latest = await request(op, id, input);
          changed = true;
          merge(latest);
          resume(latest);
        } catch (e) {
          if ((e as { code?: string })?.code === "COMPONENT_PAUSED") setPaused(target);
          throw e;
        } finally {
          active = false;
          window.clearInterval(timer);
        }
      }
      if (target === "all") setNotice(complete ? "模型已校验并修复" : "所有模型已就绪");
      if (latest) resume(latest);
    } catch (e) {
      report(e);
    } finally {
      if (changed) {
        window.dispatchEvent(new Event("podcast-components-changed"));
        if (!onReady && ref.current?.open) void loadProfiles();
      }
      setQueued([]);
      setBusy(undefined);
      setBatch([]);
      setPausing(false);
    }
  }

  return <>
    <button type="button" className="component-open" onClick={() => void show()}>
      <PackageOpen size={15} aria-hidden />{onReady ? "安装语音组件" : "模型与组件"}
    </button>
    <dialog ref={ref} className="component-manager" aria-label="模型与组件"
      onClose={() => { setConfirm(undefined); setPlan(undefined); setExpanded(undefined); }}>
      <div className="component-title"><h2>模型与组件</h2>
        <button type="button" aria-label={running ? "后台继续" : "关闭"} onClick={() => ref.current?.close()}><X size={16} /></button>
      </div>
      <div className="component-summary">
        <span role="status">{switching ? "正在切换推理后端…" : checking ? "正在检查版本…" : busy ? "正在处理 " + options[busy].name :
          batch.length ? (pausing ? "正在暂停…" : "正在下载和安装模型") :
          notice || (complete ? "四个模型已就绪" : noSource ? "未配置组件下载源" : canInstall(missing) ? (offline ? "待安装 " : "待下载 ") + formatCacheBytes(amount) : "检查组件来源后重试")}</span>
        {batch.length > 0 ? <button type="button" className="component-primary"
          disabled={pausing || !items.some(item => batch.includes(item.id) && item.progress)}
          onClick={() => {
            setPausing(true);
            void request("pause", "setup").catch(e => { setPausing(false); report(e); });
          }}>暂停全部</button> : <button type="button" className="component-primary" disabled={disabled || !canInstall(missing)}
          onClick={() => void apply("all")}>{paused === "all" ? "继续" : complete ? "一键修复" : "一键安装"}</button>}
      </div>
      {profileError && <p role="alert">{profileError}</p>}
      {onReady && <p>音频仅在本机处理。语音组件就绪后自动继续转写。</p>}
      {error && <p role="alert">{error}</p>}
      <div className="component-list">
        {profiles && !onReady ? <NativeProfileControl data={profiles}
          busy={running || choosing || !!plan || !!confirm} onChange={id => void loadProfiles(id)} /> :
          state?.override && <p>当前优先使用指定的语音配置。</p>}
        <div className="component-columns" aria-hidden><span>模型与工具</span><span>来源</span><span>大小</span><span>操作</span></div>
        {items.map(({ id, installed: present, version, bytes, progress, available }) => {
          const { name, icon: Icon, description } = options[id];
          const same = present && version === available?.version;
          const urls = available?.urls ?? [];
          const selected = expanded === id;
          const batching = batch.includes(id);
          const working = busy === id || (batching && !!progress);
          const blocked = !canInstall(modelQueue(id, installed));
          const percent = progress?.total ? Math.min(100, Math.floor(100 * progress.received / progress.total)) : undefined;
          const phase = progress?.phase === "load" ? "加载自检" : progress?.phase === "verify" ? "校验中" :
            progress?.phase === "ready" ? "下载完成 · 等待校验" : percent === undefined ? "准备中" : (progress?.phase === "local" ? "读取 " : "下载 ") + percent + "%";
          return <div className="component-row" key={id}>
            <div className="component-name"><Icon size={18} aria-hidden />
              <div><strong>{name}</strong><small>{working ? phase : (queued.includes(id) || (batching && !present)) ? "等待安装" : present ? "已安装 · " + version : description}</small></div>
            </div>
            {urls.length ? <button type="button" className="component-provider" aria-expanded={selected}
              aria-label={name + " 下载来源 " + provider(urls[0])} title={urls.join("\n")}
              onClick={() => setExpanded(selected ? undefined : id)}>{provider(urls[0])}<ChevronDown size={12} /></button>
              : <small className="component-provider">—</small>}
            <small className="component-size" title={present ? "已占用空间" : "下载大小"}>{formatCacheBytes(present ? bytes : available?.download)}</small>
            <div className="component-actions">
              {batching ? null : working ? <button type="button" onClick={() => void request("pause", id).catch(report)}>暂停</button>
                : confirm === id || plan === id ? <>
                  <button type="button" onClick={() => { setConfirm(undefined); setPlan(undefined); }}>取消</button>
                  <button type="button" disabled={disabled} onClick={() => void apply(id, confirm === id)}>
                    {confirm === id ? "移除" : same ? "修复" : "更新"}
                  </button>
                </> : <>
                  {present && <button type="button" aria-label={"移除" + name} disabled={disabled} onClick={() => { setPlan(undefined); setConfirm(id); }}><Trash2 size={14} /></button>}
                  {!available && !checking ? <small>{present ? "已安装" : id === "media" ? "暂未提供" : "不可用"}</small> :
                    <button type="button" title={blocked && available ? "运行库来源不可用" : undefined} disabled={disabled || blocked} className={present ? "" : "component-install"}
                      onClick={() => { setConfirm(undefined); if (present && paused !== id) setPlan(id); else void apply(id); }}>
                      {paused === id ? "继续" : present ? same ? "修复" : "更新" : "推荐安装"}
                    </button>}
                </>}
            </div>
            {working && <progress aria-label={name + " 安装进度"} max={100} value={percent} />}
            {selected && <div className="component-urls">{urls.map(url => <code key={url}>{url}</code>)}</div>}
          </div>;
        })}
      </div>
      {!checking && noSource && <p>已安装的模型仍可使用。要安装或修复组件，请在「高级选项」选择已签名的离线目录或指定下载源。</p>}
      {!checking && !noSource && <p>{needsRuntime ? "首次安装模型会自动安装共用运行库。" : ""}基础 FFmpeg 已内置。</p>}
      {!checking && [...new Set(items.filter(i => i.id !== "media").map(i => i.error?.message).filter(Boolean))].map(message =>
        <p key={message} role="alert">{message}</p>)}
      <details className="component-settings">
        <summary>高级选项 · 组件来源</summary>
        <button type="button" disabled={running || choosing} onClick={() => void pick()}>选择目录</button>
        <button type="button" disabled={running || checking} onClick={() => { selectedDirectory = ""; setSource(""); void refresh(""); }}>恢复默认</button>
        <div className="component-source">
          <input aria-label="组件源" placeholder="默认下载源" value={source} disabled={running}
            onChange={event => { setSource(event.target.value); setPlan(undefined); }} />
          <button type="button" disabled={running || checking} onClick={() => { selectedDirectory = source.trim().startsWith("/") ? source.trim() : ""; void refresh(); }}>应用</button>
        </div>
        <p>清单来源 · {state?.source || "未配置"}</p>
      </details>
      <div className="component-bottom">
        <button type="button" disabled={running || checking} onClick={() => { void refresh(); if (!onReady) void loadProfiles(); }}>重新检查</button>
        {suggest && onSubtitle && !running && <button type="button" onClick={() => { ref.current?.close(); onSubtitle(); }}>选择已有字幕</button>}
        <button type="button" onClick={() => ref.current?.close()}>{running ? "后台继续" : "完成"}</button>
      </div>
      {running && <p>关闭此窗口后会继续处理。</p>}
    </dialog>
  </>;
}
