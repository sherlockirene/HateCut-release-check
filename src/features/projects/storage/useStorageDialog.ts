import { useRef, useState } from "react";
import { requestStorage, storageRemovalPreview, type StorageAction, type StoragePlan, type StorageResult } from "../../../platform/nativeStorage";
import type { ProjectEntry } from "../../../platform/projects";

export function useStorageDialog(projects: ProjectEntry[], onRefresh?: () => void) {
  const [action, setAction] = useState<StorageAction>("inspect");
  const [plan, setPlan] = useState<StoragePlan>();
  const [selected, setSelected] = useState<string[]>([]);
  const [results, setResults] = useState<StorageResult[]>();
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const running = useRef(false);

  async function load(op: StorageAction, apply = false, fresh = false) {
    if (running.current || (apply && (op === "inspect" || op !== action || !plan?.token || !plan.items.length))) return;
    running.current = true;
    const ids = projects.flatMap(p => p.linked && p.storageId ? [p.storageId] : []).slice(0, 256);
    const request = <Op extends StorageAction>(target: Op, confirm: boolean) => requestStorage(target, {
      apply: confirm, selected, projects: ids, token: plan?.token,
    });
    if (fresh) { setSelected([]); setResults(undefined); }
    setStatus(apply ? op === "clean" ? "正在清理所选项目…" : "正在退出应用…" :
      op === "inspect" ? "正在检查存储…" : "正在检查清理范围…");
    setError("");
    setAction(op);
    try {
      let next: StoragePlan;
      if (op === "reset" || op === "uninstall") {
        const removal = await request(op, apply);
        // On success native exits the process; don't revive the dialog while waiting.
        if (apply) return;
        next = storageRemovalPreview(removal);
      } else {
        next = await request(op, apply);
        if (apply) {
          setResults(next.results);
          setSelected([]);
          onRefresh?.();
          const receipt = next.results ?? [];
          try { next = await request("inspect", false); }
          catch {
            const report = receipt.map(r => r.name + "：" + (r.success ? "已完成" : r.message || "未完成")).join("；");
            throw new Error(report + "。刷新占用失败，请重新检查。");
          }
        } else if (op === "inspect") {
          setSelected(old => old.filter(id => next.items.some(item => item.id === id && item.group !== "locked")));
        }
      }
      setPlan(next);
      setAction(apply ? "inspect" : op);
    } catch (e) {
      setPlan(undefined);
      setError((e as { message?: string } | null)?.message || String(e) || "检查未完成，请重试。");
      setAction("inspect");
    }
    running.current = false;
    setStatus("");
  }

  function toggle(id: string) {
    setResults(undefined);
    setSelected(old => old.includes(id) ? old.filter(k => k !== id) : [...old, id]);
  }

  return { action, plan, selected, results, status, error, isRunning: () => running.current, load, toggle };
}
