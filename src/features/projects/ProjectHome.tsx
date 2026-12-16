import { copyStartup, homeCommitted } from "../../platform/startup";
import StorageDialog from "./storage/StorageDialog";
import UpdateDialog from "../updates/UpdateDialog";
import ComponentManager from "../components/ComponentManager";
import ConfirmationDialog from "../../shared/confirmation/ConfirmationDialog";
import { AppearanceControl } from "../../shared/theme/AppearanceControl";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { AudioLines, ChevronDown, FolderOpen, HardDrive, MoreHorizontal, Plug, Plus, Trash2 } from "lucide-react";
import { performanceAvailable } from "../../platform/projectPerformance";
import type { DeletePreview } from "../../platform/nativeProjects";
import type { ProjectEntry } from "../../platform/projects";
import { formatCacheBytes } from "./projectFiles";
import { projectError } from "./projectError";
import { RecentProjectsView } from "./recent/RecentProjectsView";
import "./import/ImportPage.css";
import "./ProjectHome.css";

import type { ProjectAction } from "./recent/manageRecentProject";

type Props = {
  projects: ProjectEntry[];
  loading?: boolean;
  creating?: boolean;
  capture?: { armed: boolean; arm: (value: boolean) => void };
  error?: string;
  onReload?: () => void;
  onImport: () => void;
  onPick?: () => Promise<void>;
  onTryExample?: () => Promise<void>;
  onConnectCodex?: () => Promise<string>;
  onOpen: (id: string) => Promise<void>;
  onPreviewDelete?: (id: string) => Promise<DeletePreview>;
  onManage: (id: string, action: ProjectAction, value?: string) => Promise<string | void>;
};

export { projectError };

const stopAudio = "确认后将先停止本项目的后台音频处理。";

export function deletePrompt(name: string, preview?: DeletePreview) {
  if (!preview) return {
    label: "删除项目文件",
    description: `将永久删除「${name}」的项目文件、剪辑记录和缓存。原素材和导出文件会保留。`,
  };
  return preview.directory ? {
    label: "将文件夹移到废纸篓",
    description: stopAudio + `「${name}」的整个项目文件夹将移到废纸篓：${preview.target}。其中的原始录音、导出文件和其他内容都会一起移动。文件夹外的素材不受影响。`,
  } : {
    label: "将项目文件移到废纸篓",
    description: stopAudio + `无法确认是专属项目目录。仅将 ${preview.target} 移到废纸篓并清理可重建的缓存，保留所在文件夹和其他文件。`,
  };
}

export default function ProjectHome({ projects, creating = false, capture, loading, error, onReload, onImport, onPick, onTryExample, onOpen, onManage, onPreviewDelete, onConnectCodex }: Props) {
  const [busy, setBusy] = useState(false);
  const [menu, setMenu] = useState<string>();
  const [confirmation, setConfirmation] = useState<{ project: ProjectEntry; action: "clear" | "delete"; preview?: DeletePreview }>();
  const dateId = useId();
  const diagnosticsId = useId();
  const diagnostics = useRef<HTMLDivElement>(null);
  const more = useRef<HTMLButtonElement>(null);
  const projectMenuButton = useRef<HTMLButtonElement>(null);
  const newProjectButton = useRef<HTMLButtonElement>(null);
  const wasCreating = useRef(false);
  const [startupStatus, setStartupStatus] = useState("");
  useLayoutEffect(() => { homeCommitted(newProjectButton.current); }, []);
  useEffect(() => {
    if (!startupStatus) return;
    const timer = setTimeout(() => setStartupStatus(""), 2600);
    return () => clearTimeout(timer);
  }, [startupStatus]);
  const [rename, setRename] = useState<ProjectEntry>();
  const [nameValue, setNameValue] = useState("");
  const [feedback, setFeedback] = useState<{ error: boolean; text: string }>();

  useEffect(() => {
    const trigger = projectMenuButton.current;
    const popover = trigger?.parentElement;
    if (!menu || !trigger || !popover) return;
    const document = trigger.ownerDocument;

    const dismissOutside = (event: PointerEvent) => {
      if (!event.composedPath().includes(popover)) setMenu(undefined);
    };

    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      event.preventDefault();
      setMenu(undefined);
      if (popover.contains(document.activeElement)) trigger.focus({ preventScroll: true });
    };

    document.addEventListener("pointerdown", dismissOutside, true);
    document.addEventListener("keydown", dismissOnEscape);
    return () => {
      document.removeEventListener("pointerdown", dismissOutside, true);
      document.removeEventListener("keydown", dismissOnEscape);
    };
  }, [menu]);

  useEffect(() => {
    if (creating) {
      setMenu(undefined);
      diagnostics.current?.hidePopover?.();
    }
    else if (wasCreating.current) newProjectButton.current?.focus({ preventScroll: true });
    wasCreating.current = creating;
  }, [creating]);

  async function act(task: () => Promise<string | void>) {
    setBusy(true);
    setMenu(undefined);
    setFeedback(undefined);
    try {
      const text = await task();
      setConfirmation(undefined);
      setRename(undefined);
      if (text) setFeedback({ error: false, text });
    } catch (failure) {
      setFeedback({ error: true, text: projectError(failure) });
    } finally {
      setBusy(false);
    }
  }

  async function requestConfirmation(project: ProjectEntry, action: "clear" | "delete") {
    setFeedback(undefined);
    setMenu(undefined);
    if (action === "clear" || !project.linked) {
      setConfirmation({ project, action });
      return;
    }
    setBusy(true);
    try {
      const preview = await onPreviewDelete?.(project.id);
      if (!preview?.token || !preview.target) throw new Error("无法确认项目路径，请重新打开项目后再试。");
      setConfirmation({ project, action, preview });
    } catch (failure) {
      setFeedback({ error: true, text: projectError(failure) });
    } finally {
      setBusy(false);
    }
  }

  const clearingCache = confirmation?.action === "clear";
  const deletion = deletePrompt(confirmation?.project.name ?? "", confirmation?.preview);
  const confirmLabel = clearingCache ? "清空缓存" : deletion.label;
  const selectedCacheBytes = confirmation?.project.cacheBytes;
  const cacheUsage = selectedCacheBytes === undefined ? "" : `（当前占用 ${formatCacheBytes(selectedCacheBytes)}）`;
  const projectName = confirmation?.project.name ?? "";

  return <div className="project-home-shell" aria-busy={busy || Boolean(menu || confirmation || rename)}>
    <header className="project-home-header">
      <div className="project-toolbar">
        <div className="project-toolbar-group" role="group" aria-label="项目入口">
          <button ref={newProjectButton} type="button" className="project-new" disabled={busy} onClick={onImport}>
            <Plus size={16} aria-hidden />新建项目
          </button>
          {onPick && <button type="button" disabled={busy} onClick={() => void act(onPick)}>
            <FolderOpen size={15} aria-hidden />打开项目…
          </button>}
          {onTryExample && <button type="button" disabled={busy || creating} title="打开一份可自由剪辑和导出的虚构访谈"
            onClick={() => void act(onTryExample)}>
            <AudioLines size={15} aria-hidden />体验示例
          </button>}
        </div>
        <div className="project-toolbar-group">
          {onConnectCodex && <UpdateDialog disabled={creating || busy || Boolean(menu || confirmation || rename)} />}
          {onConnectCodex && <ComponentManager />}
          {onConnectCodex && <StorageDialog disabled={busy || creating || Boolean(loading)} projects={projects} onRefresh={onReload} />}
          {onConnectCodex && <button type="button" disabled={busy} title="安装本地 CLI 和播客剪辑技能"
            onClick={() => void act(onConnectCodex)}><Plug size={14} aria-hidden />连接 Codex</button>}
          <div className="project-appearance"><AppearanceControl /><ChevronDown size={12} aria-hidden /></div>
        </div>
      </div>
    </header>
    <main className="project-home" onKeyDown={(event) => {
      if (event.key === "Escape" && !menu && !event.defaultPrevented) setRename(undefined);
    }}>
      {import.meta.env.VITE_HATECUT_MANUAL_PREVIEW === "1" &&
        <p role="note">手测预览。可体验内置示例或新建独立项目；不使用正式项目、自动更新、本地模型或 Codex。</p>}
      <div className="project-heading">
        <h1>最近项目</h1>
        {onConnectCodex && <>
          <button ref={more} type="button" className="project-more" disabled={busy || creating}
            popoverTarget={diagnosticsId} title="诊断与性能采集">
            <MoreHorizontal size={15} aria-hidden />更多
          </button>
          <div ref={diagnostics} id={diagnosticsId} role="group" aria-label="诊断"
            popover="auto" className="project-diagnostics" onBeforeToggle={event => {
              if (event.newState !== "open" || !more.current) return;
              const bounds = more.current.getBoundingClientRect();
              event.currentTarget.style.top = Math.max(8, Math.min(bounds.bottom + 5, window.innerHeight - 188)) + "px";
            }}>
            <strong>诊断</strong>
            <button type="button" className="project-startup" disabled={creating || busy}
              title="仅复制本次启动至首页的耗时，不含项目内容或文件路径" aria-live="polite"
              onClick={() => void copyStartup().then(() => setStartupStatus("已复制启动记录"), () => setStartupStatus("复制失败，请重试"))}>
              {startupStatus || "复制启动记录"}
            </button>
            {performanceAvailable && capture && <>
              <label className="project-capture">
                打开或新建项目时采集性能
                <input type="checkbox" role="switch" checked={capture.armed} disabled={busy || creating}
                  aria-describedby={diagnosticsId + "-note"} onChange={event => capture.arm(event.target.checked)} />
              </label>
              <small id={diagnosticsId + "-note"}>在「任务概览 → 性能明细」查看。只记住开关，返回首页后停止本次采集。</small>
            </>}
          </div>
        </>}
      </div>
      {error && <div className="project-feedback"><p role="alert">{error}</p><button className="material-secondary" onClick={onReload}>重试</button></div>}
      {feedback && !confirmation && <p className="project-feedback" role={feedback.error ? "alert" : "status"}>{feedback.text}</p>}
      {busy && !feedback && !confirmation && <p className="project-feedback" role="status">正在处理项目…</p>}
      {!loading && !error && !projects.length && <div className="project-empty"><AudioLines size={28} strokeWidth={1.6} aria-hidden />
        <h2>还没有项目</h2><p>{onPick ? "把录音或项目文件拖到这里即可开始。" : "新建项目后添加录音即可开始剪辑。"}</p>
      </div>}
      {loading && !projects.length && <p className="project-empty" role="status">正在读取本地项目…</p>}
      <RecentProjectsView projects={projects} dateId={dateId} busy={busy} loading={loading}
        menu={menu} renameId={rename?.id} nameValue={nameValue}
        onOpen={id => void act(() => onOpen(id))} onAction={(id, action) => void act(() => onManage(id, action))}
        onConfirmAction={(project, action) => void requestConfirmation(project, action)} onToggleMenu={(key, button) => {
          projectMenuButton.current = button;
          setMenu(menu === key ? undefined : key);
        }}
        onStartRename={project => { setRename(project); setNameValue(project.name); setMenu(undefined); }}
        onSubmitRename={id => { if (nameValue.trim()) void act(() => onManage(id, "rename", nameValue.trim())); }}
        onNameChange={setNameValue} onCancelRename={() => setRename(undefined)} />
    </main>
    <ConfirmationDialog
      open={!!confirmation}
      onOpenChange={open => { if (!open) setConfirmation(undefined); }}
      restoreFocus={() => {
        const button = projectMenuButton.current;
        (button?.isConnected ? button : newProjectButton.current)?.focus();
      }}
      title={`${confirmLabel}？`}
      description={clearingCache
        ? (confirmation?.project.linked ? stopAudio + "如已启用全量播放缓存，将同时关闭。" : "") + `将清空「${projectName}」的缓存${cacheUsage}。下次试听时可能需要重新生成缓存。项目文件、剪辑记录、已完成的转写和原素材会保留。`
        : deletion.description}
      confirmLabel={confirmLabel}
      destructive={!clearingCache}
      icon={clearingCache ? <HardDrive size={22} /> : <Trash2 size={22} />}
      busy={busy}
      error={feedback?.error ? feedback.text : undefined}
      onConfirm={() => { if (confirmation) void act(() => onManage(confirmation.project.id, confirmation.action, confirmation.preview?.token)); }}
    />
  </div>;
}
