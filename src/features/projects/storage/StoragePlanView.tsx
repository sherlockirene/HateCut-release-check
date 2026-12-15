import { useId } from "react";
import {
  ArrowDown, AudioLines, Check, ChevronRight, CircleAlert, Cpu, Download, Files, FolderClosed,
  Globe, HardDrive, LockKeyhole, Plug, Settings2, ShieldCheck, TriangleAlert,
} from "lucide-react";
import type { StorageAction, StorageItem, StoragePlan, StorageResult } from "../../../platform/nativeStorage";

export const labels = {
  inspect: "存储与卸载",
  clean: "清理清单",
  reset: "重置应用数据",
  uninstall: "退出并卸载",
};
const groups = { clear: "可清理", optional: "影响部分功能", locked: "只展示" };

function format(bytes: number) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let n = bytes, i = 0;
  while (n >= 1024 && i < units.length - 1) { n /= 1024; i++; }
  return Number(n.toFixed(1)) + " " + units[i];
}

function itemIcon(id: string) {
  if (id.startsWith("project:")) return AudioLines;
  if (id.startsWith("disk:") || id.includes("界面")) return Globe;
  if (id === "downloads") return Download;
  if (id.includes("Codex")) return Plug;
  if (id === "app") return HardDrive;
  if (id.includes("工程") || id === "original") return FolderClosed;
  if (id.startsWith("info:")) return Settings2;
  return Cpu;
}

function StorageRow({ item, overview, checked, onToggle }: {
  item: StorageItem; overview: boolean; checked: boolean; onToggle: (id: string) => void;
}) {
  const Icon = itemIcon(item.id);
  const description = useId();
  const hasDetails = item.paths.length > 0;
  const content = <>
    <span className="storage-item-icon"><Icon size={17} strokeWidth={1.8} aria-hidden /></span>
    <span className="storage-copy">
      <strong>{item.name}{hasDetails && <ChevronRight size={12} aria-hidden />}</strong>
      <span id={description}>{item.note}</span>
    </span>
    <span className="storage-size">{item.bytes || hasDetails ? format(item.bytes) : "—"}</span>
  </>;
  return <div className="storage-row" data-selected={checked || undefined}>
    {hasDetails ? <details>
      <summary>{content}</summary>
      <ul>{item.paths.map(path => <li key={path}><code>{path}</code></li>)}</ul>
    </details> : <div className="storage-line">{content}</div>}
    {overview && (item.group === "locked" ?
      <span className="storage-read-only" aria-label="仅展示"><LockKeyhole size={13} aria-hidden /></span> :
      <label className="storage-choice">
        <input type="checkbox" aria-label={item.name} aria-describedby={description}
          checked={checked} onChange={() => onToggle(item.id)} />
        <Check size={13} strokeWidth={3} aria-hidden />
      </label>)}
  </div>;
}

type ViewProps = {
  action: StorageAction;
  plan: StoragePlan;
  selected: string[];
  results?: StorageResult[];
  onToggle: (id: string) => void;
  onPreview: (action: StorageAction) => void;
  onConfirm: () => void;
  onClose: () => void;
};

export function StoragePlanView({ action, plan, selected, results, onToggle, onPreview, onConfirm, onClose }: ViewProps) {
  const overview = action === "inspect";
  const cleanup = action === "clean";
  const picked = plan.items.filter(item => item.group !== "locked" && selected.includes(item.id));
  const amount = picked.reduce((sum, row) => sum + row.bytes, 0);
  const sections = Object.entries(groups)
    .map(([key, title]) => ({ key, title, entries: plan.items.filter(item => item.group === key) }))
    .filter(section => section.entries.length);
  const settled = results?.filter(r => r.success).length ?? 0;
  return <>
    <div className="storage-body">
      {overview ? <>
        <div className="storage-totals">
          <div><span><HardDrive size={15} aria-hidden />应用数据</span><strong>{format(plan.bytes)}</strong></div>
          <div><span><Files size={15} aria-hidden />已知项目缓存</span><strong>{format(plan.projectBytes ?? 0)}</strong></div>
        </div>
        <p className="storage-caption">按文件大小估算，不含应用本体。仅统计最近列表中可读取的外部项目缓存。</p>
        {!!results?.length && <div className="storage-feedback" role="status">
          <strong>{settled === results.length ? "已处理所选项目" : "部分项目未完成"} · {settled} / {results.length}</strong>
          {results.filter(r => !r.success).map(r => <p key={r.id}>{r.name}：{r.message || "请重新检查。"}</p>)}
        </div>}
      </> : <>
        <div className="storage-preview-total"><span>{cleanup ? "已选 " + plan.items.length + " 项" : "将永久删除"}</span>
          <strong>{format(plan.bytes)}</strong></div>
        <div className={cleanup ? "storage-advice" : "storage-warning"} role="alert">
          {cleanup ? <ShieldCheck size={16} aria-hidden /> : <TriangleAlert size={16} aria-hidden />}
          <p>{cleanup ? "仅处理下列内容。保留原始素材和剪辑记录，实际释放空间可能与估算不同。" :
            "请先备份。退出后永久删除内部工程、媒体副本、模型、设置和缓存。保留 Codex 技能和集成。" +
            (action === "uninstall" ? "当前应用也会被删除。" : "保留应用程序。")}</p>
        </div>
      </>}
      {!plan.items.length && <p className="storage-empty">没有可清理的内容</p>}
      {sections.map(({ key, title, entries }, position) => {
        return <section key={key} className={"storage-section storage-" + key}>
          {(overview || cleanup) && <div className="storage-section-line">
            <h3 tabIndex={-1}>{key === "optional" && <CircleAlert size={14} aria-hidden />}{title}
              {overview && <span>{entries.length}</span>}
            </h3>
            {overview && position === 0 && sections.length > 1 && <nav aria-label="跳到其他分组">
              {sections.slice(1).map(section => <button key={section.key} type="button"
                onClick={event => {
                  const target = event.currentTarget.closest(".storage-body")
                    ?.querySelector<HTMLElement>(".storage-" + section.key + " h3");
                  target?.focus({ preventScroll: true });
                  target?.scrollIntoView({ block: "start" });
                }}>{section.title} {section.entries.length}<ArrowDown size={11} aria-hidden /></button>)}
            </nav>}
          </div>}
          <div className="storage-list">{entries.map(item => <StorageRow key={item.id} item={item}
            overview={overview} checked={overview && picked.includes(item)} onToggle={onToggle} />)}</div>
        </section>;
      })}
      {overview && <details className="storage-danger">
        <summary><TriangleAlert size={15} aria-hidden />重置与卸载<ChevronRight size={14} aria-hidden /></summary>
        <p>两项操作都会退出应用并永久删除内部工程和媒体副本，请先备份。保留 Codex 技能和集成。</p>
        <div className="storage-buttons">
          <button type="button" onClick={() => onPreview("reset")}>{labels.reset}…</button>
          <button type="button" onClick={() => onPreview("uninstall")}>{labels.uninstall}…</button>
        </div>
      </details>}
    </div>
    <div className="storage-footer">
      {overview ? <>
        <span className="storage-selection" aria-live="polite">{picked.length ?
          "已选 " + picked.length + " 项 · 约 " + format(amount) : "尚未选择"}</span>
        <div className="storage-buttons">
          <button type="button" data-storage-safe onClick={onClose}>完成</button>
          <button type="button" className="storage-primary" disabled={!picked.length}
            onClick={() => onPreview("clean")}>查看清理清单</button>
        </div>
      </> : <>
        <span className="storage-selection">{cleanup ? "请核对清理范围" : "此操作不可撤销"}</span>
        <div className="storage-buttons">
          <button type="button" data-storage-safe onClick={() => onPreview("inspect")}>取消</button>
          <button type="button" className="storage-confirm" disabled={!plan.items.length}
            onClick={onConfirm}>{cleanup ? "确认清理" : "确认" + labels[action]}</button>
        </div>
      </>}
    </div>
  </>;
}
