import {
  createProjectSnapshot, deleteProjectSnapshot, listProjectSnapshots, renameProjectSnapshot, restoreProjectSnapshot,
  type ProjectSnapshot as Snapshot,
} from "../../../platform/nativeProjectSnapshots";
import { History, Trash2 } from "lucide-react";
import { useId, useRef, useState } from "react";
import ConfirmationDialog from "../../../shared/confirmation/ConfirmationDialog";
import { projectError } from "../../projects/projectError";
import { formatCacheBytes } from "../../projects/projectFiles";
import { clockLabel } from "../../timeline/WorkspaceTimeline";
import { snapshotTree, type VersionNode } from "./snapshotTree";
import "./ProjectSnapshots.css";

export default function ProjectSnapshots({ path, revision, onRestore }: {
  path: string; revision: number; onRestore(result: { revision: number; change: number }): Promise<void>;
}) {
  const panelId = useId();
  const [items, setItems] = useState<Snapshot[]>([]);
  const [name, setName] = useState("");
  const [rename, setRename] = useState<{ id: number; name: string }>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [confirmation, setConfirmation] = useState<{ op: "restore" | "delete"; item: Snapshot; revision: number }>();
  const [panel, setPanel] = useState<HTMLElement | null>(null);
  const confirmationTrigger = useRef<HTMLButtonElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const reload = async () => setItems(await listProjectSnapshots(path));
  async function run(action: () => Promise<unknown>) {
    setBusy(true);
    setError("");
    try { await action(); }
    catch (failure) { setError(projectError(failure)); }
    finally { setBusy(false); }
  }

  function requestConfirmation(op: "restore" | "delete", item: Snapshot, button: HTMLButtonElement) {
    confirmationTrigger.current = button;
    setError("");
    setConfirmation({ op, item, revision });
  }

  async function confirm() {
    if (!confirmation) return;
    const { op, item, revision } = confirmation;
    await run(async () => {
      if (op === "restore") {
        const restored = await restoreProjectSnapshot(path, item.id, revision);
        setConfirmation(undefined);
        await onRestore(restored);
      } else {
        await deleteProjectSnapshot(path, item.id);
        confirmationTrigger.current = null;
        setConfirmation(undefined);
      }
      await reload();
    });
  }

  function renderTree(nodes: VersionNode<Snapshot>[]) {
    return <ul className="version-tree">{nodes.map(({ item, children, missingParent }) => (
      <li key={item.id}>
        <div className="version-entry" data-active={item.active || undefined}>
          {rename?.id === item.id ? <form onSubmit={event => {
            event.preventDefault();
            if (!rename.name.trim()) return;
            void run(async () => {
              await renameProjectSnapshot(path, item.id, rename.name);
              setRename(undefined);
              await reload();
            });
          }}>
            <input aria-label="新的快照名称" value={rename.name} maxLength={120} required autoFocus
              onChange={event => setRename({ id: item.id, name: event.target.value })} />
            <button disabled={busy || !rename.name.trim()}>保存</button>
            <button type="button" disabled={busy} onClick={() => setRename(undefined)}>取消</button>
          </form> : <>
            <div className="version-description">
              <strong>{item.name}</strong>
              {item.active && <small>当前来源</small>}
              {missingParent && <small>上级版本已删除</small>}
              {!item.lineageKnown && <small>旧快照 · 来源未记录</small>}
              <small>{new Date(item.createdMs).toLocaleString("zh-CN", { dateStyle: "short", timeStyle: "short" })}
                {" · "}{clockLabel(item.durationFrames / 48000)}{" · "}新增 {formatCacheBytes(item.addedBytes)}</small>
              {(item.transcriptionPending > 0 || item.alignmentPending > 0) && <small>
                {[
                  item.transcriptionPending > 0 && `${item.transcriptionPending} 段待转写`,
                  item.alignmentPending > 0 && `${item.alignmentPending} 段待对齐`,
                ].filter(Boolean).join(" · ")}
              </small>}
            </div>
            <div className="version-actions">
              <button type="button" disabled={busy} onClick={event => requestConfirmation("restore", item, event.currentTarget)}>恢复</button>
              <button type="button" disabled={busy} onClick={() => setRename({ id: item.id, name: item.name })}>重命名</button>
              <button type="button" disabled={busy} onClick={event => requestConfirmation("delete", item, event.currentTarget)}>删除</button>
            </div>
          </>}
        </div>
        {children.length > 0 && renderTree(children)}
      </li>
    ))}</ul>;
  }

  const deleting = confirmation?.op === "delete";
  const confirmLabel = deleting ? "删除快照" : "恢复快照";

  return <div className="project-snapshots">
    <button type="button" popoverTarget={panelId} className="editor-icon" aria-label="工程版本" title="工程版本">
      <History size={16} /> <span>版本</span>
    </button>
    <section ref={setPanel} id={panelId} popover="auto" className="project-snapshots-panel" aria-label="工程快照列表" aria-busy={busy}
      onToggle={event => {
        if (event.newState === "open") void run(reload);
        else {
          setConfirmation(undefined);
          setRename(undefined);
        }
      }}>
      <h2>工程快照</h2>
      <form onSubmit={(event) => {
        event.preventDefault();
        if (!name.trim()) return;
        void run(async () => {
          await createProjectSnapshot(path, name);
          setName("");
          await reload();
        });
      }}>
        <input ref={nameInput} aria-label="快照名称" placeholder="例如：转写完成" value={name} maxLength={120}
          onChange={(event) => setName(event.target.value)} required />
        <button disabled={busy || !name.trim()}>保存快照</button>
      </form>
      {error && !confirmation && <p role="alert">{error}</p>}
      {/* Keep the modal above the native popover by rendering it inside the top layer. */}
      <ConfirmationDialog
        container={panel}
        open={!!confirmation}
        onOpenChange={open => {
          if (!open) {
            setError("");
            setConfirmation(undefined);
          }
        }}
        restoreFocus={() => {
          const button = confirmationTrigger.current;
          (button?.isConnected && !button.disabled ? button : nameInput.current)?.focus();
        }}
        title={`${confirmLabel}？`}
        description={deleting
          ? `删除「${confirmation?.item.name ?? ""}」后，将无法从这个快照恢复工程。`
          : `恢复到「${confirmation?.item.name ?? ""}」。如果当前工程有未保存的更改，系统会先保存一个恢复点。`}
        confirmLabel={confirmLabel}
        destructive={deleting}
        icon={deleting ? <Trash2 size={22} /> : <History size={22} />}
        busy={busy}
        error={error}
        onConfirm={() => void confirm()}
      />
      {!items.length && !busy && <p>还没有快照。</p>}
      {items.length > 0 && <div className="version-tree-scroll">{renderTree(snapshotTree(items))}</div>}
    </section>
  </div>;
}
