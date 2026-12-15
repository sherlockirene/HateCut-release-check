import { AudioLines, HardDrive, MoreHorizontal } from "lucide-react";
import type { ProjectEntry } from "../../../platform/projects";
import type { ProjectAction } from "./manageRecentProject";
import { formatCacheBytes } from "../projectFiles";

type Props = {
  projects: ProjectEntry[];
  dateId: string;
  busy: boolean;
  loading?: boolean;
  menu?: string;
  renameId?: string;
  nameValue: string;
  onOpen(id: string): void;
  onAction(id: string, action: ProjectAction): void;
  onConfirmAction(project: ProjectEntry, action: "clear" | "delete"): void;
  onToggleMenu(key: string, button: HTMLButtonElement): void;
  onStartRename(project: ProjectEntry): void;
  onSubmitRename(id: string): void;
  onNameChange(name: string): void;
  onCancelRename(): void;
};

export function RecentProjectsView({ projects, dateId, busy, loading, menu, renameId, nameValue,
  onOpen, onAction, onConfirmAction, onToggleMenu, onStartRename, onSubmitRename, onNameChange, onCancelRename }: Props) {
  if (!projects.length) return null;
  return <ul className="project-list" role="list" aria-label="最近项目列表" aria-busy={loading || busy}>
    {projects.map((project, index) => {
      const { id, name, updated, linked, cacheBytes } = project;
      const action = (op: ProjectAction) => onAction(id, op);
      const cache = `${id}-cache`;
      const timestampId = `${dateId}-${index}`;
      return <li className="project-row" key={id} onDoubleClick={(event) => {
        if (!busy && event.target instanceof Element && !event.target.closest("button, input, .project-menu")) onOpen(id);
      }}>
        <button type="button" className="project-name" disabled={busy} onClick={() => onOpen(id)}
          title={name} aria-label={name} aria-describedby={updated > 0 ? timestampId : undefined}>
          <span className="project-symbol"><AudioLines size={18} strokeWidth={1.7} aria-hidden /></span>
          <span className="project-name-details">
            <span className="project-title-text">{name}</span>
            {updated > 0 && <time dateTime={new Date(updated).toISOString()} id={timestampId}>
              {new Date(updated).toLocaleString("zh-CN", { dateStyle: "short", timeStyle: "short" })}
            </time>}
          </span>
        </button>
        <div className="project-popover">
          <button className="project-cache" disabled={busy} aria-label={`${name} 的缓存 ${formatCacheBytes(cacheBytes)}`} aria-expanded={menu === cache}
            onClick={event => onToggleMenu(cache, event.currentTarget)}><HardDrive size={13} aria-hidden />{formatCacheBytes(cacheBytes)}</button>
          {menu === cache && <div className="project-menu">
            {linked && <button disabled={!project.cacheAvailable} onClick={() => action("reveal-cache")}>打开缓存位置</button>}
            <button disabled={cacheBytes === 0 && !project.retainPlayback} onClick={() => onConfirmAction(project, "clear")}>清空缓存…</button>
          </div>}
        </div>
        <div className="project-popover">
          <button className="project-icon" disabled={busy} aria-label={`${name} 的项目操作`} aria-expanded={menu === id}
            onClick={event => onToggleMenu(id, event.currentTarget)}><MoreHorizontal size={19} /></button>
          {menu === id && <div className="project-menu">
            {linked && <>
              <button onClick={() => onStartRename(project)}>重命名</button>
              <button onClick={() => action("reveal")}>在文件管理器显示</button>
              <button onClick={() => action("save-as")}>另存为 .podedit…</button>
              <button onClick={() => action("pack")}>打包项目和素材…</button>
              <button onClick={() => action("remove")}>从最近项目移除</button>
            </>}
            <button className="project-danger" onClick={() => onConfirmAction(project, "delete")}>删除项目…</button>
          </div>}
        </div>
        {renameId === id && <form className="project-rename" onSubmit={(event) => {
          event.preventDefault(); onSubmitRename(id);
        }}><input aria-label="项目显示名称" value={nameValue} onChange={(event) => onNameChange(event.target.value)} autoFocus required />
          <button type="button" className="material-secondary" onClick={onCancelRename}>取消</button>
          <button className="material-secondary" type="submit">保存</button>
        </form>}
      </li>;
    })}
  </ul>;
}
