import { useId, useLayoutEffect, useRef } from "react";
import { HardDrive, TriangleAlert, X } from "lucide-react";
import type { ProjectEntry } from "../../../platform/projects";
import { labels, StoragePlanView } from "./StoragePlanView";
import { useStorageDialog } from "./useStorageDialog";
import "../../components/ComponentManager.css";
import "./StorageDialog.css";

type Props = { disabled: boolean; projects?: ProjectEntry[]; onRefresh?: () => void };

export default function StorageDialog({ disabled, projects = [], onRefresh }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const heading = useId();
  const { action, plan, selected, results, status, error, isRunning, load, toggle } = useStorageDialog(projects, onRefresh);
  const busy = Boolean(status);
  useLayoutEffect(() => {
    const dialog = ref.current;
    if (!dialog?.open) return;
    dialog.querySelector(".storage-body")?.scrollTo(0, 0);
    dialog.querySelector<HTMLElement>(busy ? "h2" : "[data-storage-safe]")?.focus({ preventScroll: true });
  }, [busy, action, plan, error]);
  const close = () => { if (!isRunning()) ref.current?.close(); };
  return <>
    <button ref={trigger} type="button" className="component-open" disabled={disabled} onClick={() => {
      ref.current?.showModal();
      void load("inspect", false, true);
    }}><HardDrive size={15} aria-hidden />存储与卸载</button>
    <dialog className="storage-dialog" ref={ref} aria-labelledby={heading}
      onCancel={event => { if (isRunning()) event.preventDefault(); }}
      onClose={() => trigger.current?.focus({ preventScroll: true })}>
      <div className="storage-header">
        <h2 id={heading} tabIndex={-1}>{labels[action]}</h2>
        <button type="button" disabled={busy} aria-label="关闭" onClick={close}><X size={16} aria-hidden /></button>
      </div>
      {busy && <div className="storage-body storage-state" role="status">
        <progress aria-label={status} /><p>{status}</p>
      </div>}
      {error && <div className="storage-body storage-state">
        <TriangleAlert size={24} aria-hidden />
        <p role="alert">{error}</p>
        <button type="button" data-storage-safe onClick={() => void load("inspect", false, true)}>重新检查</button>
      </div>}
      {!busy && !error && plan && <StoragePlanView plan={plan} action={action} selected={selected} results={results}
        onToggle={toggle}
        onPreview={op => void load(op)} onClose={close} onConfirm={() => void load(action, true)} />}
    </dialog>
  </>;
}
