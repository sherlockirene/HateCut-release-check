import { projectType } from "../shared/product";
import { isTauri } from "@tauri-apps/api/core";
import { connectEditorSkill } from "../platform/nativeEditorHandoff";
import { LiveDemo } from "../platform/liveDemo";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import App from "../features/editor/App";
import { localEditorLayout } from "../features/editor/workspace/editorLayout";
import ImportPage, { useDroppedPaths } from "../features/projects/import/ImportPage";
import SharedSourceEditor from "../features/editor/SharedSourceEditor";
import ProjectHome from "../features/projects/ProjectHome";
import ProjectRelinkView from "../features/projects/relink/ProjectRelinkView";
import { useProjectRelink } from "../features/projects/relink/useProjectRelink";
import { manageRecentProject } from "../features/projects/recent/manageRecentProject";
import { projectError } from "../features/projects/projectError";
import { readRecentProjects, rememberRecentSource, sourcePrefix } from "../features/projects/recent/recentProjects";
import { useRecentProjects } from "../features/projects/recent/useRecentProjects";
import { isProjectFile, projectExtensions, projectName } from "../features/projects/projectFiles";
import type { Workspace } from "../shared/workspace";
import { expandEditorWindow, restoreHomeWindow } from "../platform/editorWindow";
import {
  chooseDesktopProjectFile, createDesktopProject, createIntroDemo, introDemoAvailable, listenForDesktopProjectOpen, prepareDesktopProjectOpen,
  previewDesktopDelete, setActiveDesktopProject, takePendingDesktopProjectOpen, type ImportItem,
} from "../platform/nativeProjects";
import { ProjectPerformance, performanceAvailable, readCapturePreference } from "../platform/projectPerformance";
import { readLocalMedia, type ImportedMedia } from "../features/projects/import/importMedia";
import {
  createProject, readProject, touchProject, writeEdit, writeProjectCache,
  type SavedEdit, type SourceProject,
} from "../platform/projects";

type Session = { workspace: Workspace; media?: ImportedMedia; id?: string; edit?: SavedEdit; sourceProject?: SourceProject };

export default function AppShell() {
  const [page, setPage] = useState<"home" | "import" | "editor">("home");
  const [multitrackPath, setMultitrackPath] = useState<string>();
  const [projectTitle, setProjectTitle] = useState<string>();
  const [initialPaths, setInitialPaths] = useState<string[]>();
  const relink = useProjectRelink(openSourceProject, openProjectFile);
  const { missing } = relink;
  const desktop = isTauri();
  const [hasIntroDemo, setHasIntroDemo] = useState(false);
  useEffect(() => {
    if (!desktop) return;
    let active = true;
    void introDemoAvailable().then(available => { if (active) setHasIntroDemo(available); }, () => {});
    return () => { active = false; };
  }, [desktop]);
  const [live] = useState(() => import.meta.env.DEV && desktop ? new LiveDemo() : undefined);
  const demoPath = useRef<string>(undefined);
  const opening = useRef(0);
  const [armed, setArmed] = useState(() => performanceAvailable && desktop && readCapturePreference());
  const [performance] = useState(() => performanceAvailable && desktop ? new ProjectPerformance(setArmed, armed) : undefined);
  const enter = (path: string, mount: () => void) => performance ? performance.enter(path, mount) : mount();
  async function returnHome() {
    try { await performance?.leave(); }
    catch { setListError("未能停止性能采集，请重试。"); }
    setMultitrackPath(undefined);
    await home();
  }
  const [session, setSession] = useState<Session>();
  const { projects, loading, listError, setListError, loadProjects } = useRecentProjects(desktop);
  const [saveError, setSaveError] = useState("");
  const [saveStatus, setSaveStatus] = useState("");
  const latestEdit = useRef<SavedEdit | undefined>(undefined);
  const pendingSave = useRef(Promise.resolve());

  const demo = multitrackPath && multitrackPath === demoPath.current ? live : undefined;
  useEffect(() => live?.connect(), [live]);
  useLayoutEffect(() => {
    if (!live) return;
    if (demoPath.current && !demo) {
      demoPath.current = undefined;
      live.leave();
    }
    live.home = (path) => {
      if (page !== "home" || opening.current || multitrackPath || session || missing || demoPath.current ||
        document.querySelector('dialog[open], [role="dialog"], [role="alertdialog"], .project-home-shell[aria-busy="true"]')) return "busy";
      if (loading) return "loading";
      if (path) {
        // No recent entry, active-agent handoff, or consumption of the user's
        // one-shot performance capture for the next real project.
        demoPath.current = path;
        setProjectTitle("临时演示 · 测试信号（不保存）");
        setMultitrackPath(path);
        setPage("editor");
      }
      return "ready";
    };
  });
  const activePath = demo ? undefined : multitrackPath ?? (page === "editor" ? session?.sourceProject?.path : undefined);
  const editing = Boolean(multitrackPath || page === "editor");
  const homeAfterEditing = useRef(false);
  const windowResize = useRef(Promise.resolve());
  useEffect(() => {
    if (!desktop) return;
    if (editing) homeAfterEditing.current = true;
    else if (page !== "home" || !homeAfterEditing.current) return;
    let current = true;
    windowResize.current = windowResize.current.then(async () => {
      if (!current) return;
      if (editing) await expandEditorWindow(() => current);
      else {
        await restoreHomeWindow(() => current);
        if (current) homeAfterEditing.current = false;
      }
    }).catch(console.error);
    return () => { current = false; };
  }, [desktop, editing, page]);
  useEffect(() => {
    if (desktop) void setActiveDesktopProject(activePath ?? null).catch(console.error);
  }, [desktop, activePath]);

  useEffect(() => { if (page === "home" && !multitrackPath) void loadProjects(); }, [page, multitrackPath, loadProjects]);

  function open(next: Session) {
    latestEdit.current = undefined;
    setSaveError("");
    setSaveStatus(next.id ? "已保存" : "");
    setSession(next);
    setPage("editor");
    window.scrollTo(0, 0);
  }

  const save = useCallback((edit: SavedEdit) => {
    if (!session?.id) return;
    latestEdit.current = edit;
    setSaveStatus("正在保存…");
    const id = session.id;
    pendingSave.current = pendingSave.current.then(async () => {
      try {
        await writeEdit(id, edit);
        if (latestEdit.current === edit) { setSaveError(""); setSaveStatus("已保存"); }
      } catch (failure) {
        setSaveError(`保存项目失败。 ${projectError(failure)} 可点「返回首页」重试保存。`);
      }
    });
  }, [session?.id]);

  async function home() {
    if (session?.id) {
      await pendingSave.current;
      try {
        if (latestEdit.current) await writeEdit(session.id, latestEdit.current);
      } catch (failure) {
        setSaveError(`保存项目失败。 ${projectError(failure)} 可点「返回首页」重试保存。`);
        return;
      }
    }
    setSession(undefined);
    setPage("home");
    window.scrollTo(0, 0);
  }

  async function create(media: ImportedMedia, audio: File, text?: File, sourceProject?: SourceProject) {
    const cache = { workspace: media.workspace, draft: media.draft, preparedAudio: media.preparedAudio };
    const id = await createProject(audio.name, audio, text ? { name: text.name, file: text } : undefined, cache, sourceProject);
    open({ id, workspace: media.workspace, media, sourceProject });
  }

  async function openSourceProject(path: string, name: string) {
    await enter(path, () => {
      rememberRecentSource(path, name);
      relink.close();
      setSession(undefined);
      setPage("editor");
      setProjectTitle(name);
      setMultitrackPath(path);
    });
  }

  async function openProjectFile(path: string, name = projectName(path)) {
    opening.current++;
    try { await loadFile(path, name); }
    finally { opening.current--; }
  }

  async function loadFile(path: string, name: string) {
    const info = await prepareDesktopProjectOpen(path);
    name = info.title || name;
    if (info.missingMedia.length) {
      relink.show({ path, files: info.missingMedia, name });
    } else await openSourceProject(path, name);
  }

  async function pickProject() {
    opening.current++;
    try {
      const path = await chooseDesktopProjectFile(projectType, projectExtensions);
      if (path) await openProjectFile(path);
    } finally { opening.current--; }
  }

  async function createNative(name: string, items: ImportItem[], append: boolean, retainPlayback?: boolean, cacheBudgetMib?: number) {
    const path = await createDesktopProject(name, items, append, retainPlayback, cacheBudgetMib);
    if (path) await openSourceProject(path, name);
  }

  function receiveHomeFiles(paths: string[]) {
    if (document.querySelector('[role="alertdialog"], dialog[open]')) return;
    const project = paths.find(isProjectFile);
    if (project) { void openProjectFile(project).catch((failure) => setListError(projectError(failure))); return; }
    setInitialPaths(paths);
    setPage("import");
  }
  useDroppedPaths(receiveHomeFiles, page === "home" && !multitrackPath && !missing);

  useEffect(() => {
    if (!desktop) return;
    let active = true;
    async function receive() {
      if (document.querySelector('[data-update-stage="installing"]')) return;
      const path = await takePendingDesktopProjectOpen().catch(() => null);
      if (active && path) void openProjectFile(path).catch((failure) => setListError(projectError(failure)));
    }
    const subscription = listenForDesktopProjectOpen(() => void receive());
    void subscription.then(() => receive(), () => {});
    function key(event: KeyboardEvent) {
      if (event.target instanceof Element && event.target.closest('[role="alertdialog"]')) return;
      if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "o") {
        event.preventDefault();
        if (document.querySelector("dialog[open]")) return;
        void pickProject().catch((failure) => setListError(projectError(failure)));
      }
    }
    window.addEventListener("keydown", key);
    return () => {
      active = false;
      window.removeEventListener("keydown", key);
      void subscription.then((unlisten) => unlisten(), () => {});
    };
  }, [desktop]);

  async function reopen(id: string) {
    if (id.startsWith(sourcePrefix)) {
      const path = id.slice(sourcePrefix.length);
      await openProjectFile(path, readRecentProjects().find((project) => project.id === id)?.name ?? projectName(path));
      return;
    }
    const { project, edit, cache } = await readProject(id);
    const file = new File([project.audio], project.name, { type: project.audio.type });
    const subtitle = project.subtitle && new File([project.subtitle.file], project.subtitle.name);
    const media = await readLocalMedia(file, subtitle, cache);
    if (!cache) await writeProjectCache(id, { workspace: media.workspace, draft: media.draft, preparedAudio: media.preparedAudio });
    await touchProject(id);
    const mount = () => open({ id, workspace: media.workspace, media, edit, sourceProject: project.sourceProject });
    if (project.sourceProject) await enter(project.sourceProject.path, mount);
    else mount();
  }

  if (missing) return <ProjectRelinkView files={missing.files} busy={relink.busy} error={relink.error}
    onCancel={relink.close} onOpenWithoutMedia={relink.openWithoutMedia} onChooseFolder={relink.chooseFolder} />;

  if (multitrackPath) return <SharedSourceEditor key={multitrackPath} path={multitrackPath} liveDemo={demo} projectTitle={projectTitle} onHome={() => void returnHome()} />;

  if (page === "editor" && session?.media && session.sourceProject) {
    return <SharedSourceEditor key={session.sourceProject.path} path={session.sourceProject.path} onHome={() => void returnHome()}
      paired={{ media: session.media, stream: session.sourceProject.stream, edit: () => latestEdit.current ?? session.edit, save, error: saveError, saveStatus }} />;
  }

  if (page === "editor" && session) {
    return <App layoutStorage={localEditorLayout} demo={session.workspace} media={session.media}
      onHome={stop => { stop(); void home(); }} savedEdit={session.edit} projectError={saveError} saveStatus={saveStatus} onSave={session.id ? save : undefined} />;
  }
  if (page === "import" && !desktop) {
    return <ImportPage onImport={create} onBack={() => void home()} />;
  }
  const creating = page === "import";
  return <>
    <ProjectHome creating={creating} projects={projects} loading={loading} error={listError} onReload={() => void loadProjects()}
      capture={performance ? { armed, arm: value => performance.arm(value) } : undefined}
      onImport={() => { setInitialPaths(undefined); setPage("import"); }} onPick={desktop ? pickProject : undefined} onOpen={reopen}
      onTryExample={desktop && hasIntroDemo ? async () => openProjectFile(await createIntroDemo()) : undefined}
      onManage={(id, action, value) => manageRecentProject(desktop, loadProjects, id, action, value)}
      onPreviewDelete={desktop ? id => previewDesktopDelete(id.slice(sourcePrefix.length)) : undefined}
      onConnectCodex={desktop && import.meta.env.VITE_HATECUT_MANUAL_PREVIEW !== "1" ? async () => {
        const result = await connectEditorSkill();
        if (!result.connected) throw new Error("Codex 集成文件未就绪。");
        return "已连接 Codex。打开工程后可以直接在 Codex 中说「帮我粗剪这期播客」。";
      } : undefined} />
    {creating && <ImportPage initialPaths={initialPaths} onSubmit={createNative}
      onBack={() => { setInitialPaths(undefined); setPage("home"); }} />}
  </>;
}
