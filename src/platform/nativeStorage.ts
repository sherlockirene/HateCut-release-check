import { invoke } from "@tauri-apps/api/core";

type RemovalAction = "reset" | "uninstall";
export type StorageAction = "inspect" | "clean" | RemovalAction;
type StorageGroup = "clear" | "optional" | "locked";
export type StorageItem = { id: string; name: string; note: string; group: StorageGroup; paths: string[]; bytes: number };
export type StorageResult = { id: string; name: string; success: boolean; message?: string | null };

export type StoragePlan = {
  bytes: number;
  items: StorageItem[];
  projectBytes?: number;
  applied?: boolean;
  token?: string;
  results?: StorageResult[];
};

type RemovalPlan = { items: { path: string; name: string; bytes: number }[]; token?: string; bytes: number; applied: boolean };
type StorageResponse<Op extends StorageAction> = Op extends RemovalAction ? RemovalPlan : StoragePlan;

type Request = { apply: boolean; selected: string[]; projects: string[]; token?: string };

export function requestStorage<Op extends StorageAction>(op: Op, { apply, selected, projects, token }: Request) {
  return invoke<StorageResponse<Op>>("storage_action", {
    op, apply, selected: op === "clean" ? selected : [], projects, token: apply ? token : null,
  });
}

export function storageRemovalPreview(plan: RemovalPlan): StoragePlan {
  return { ...plan, items: plan.items.map(item => ({
    id: item.path, name: item.name, bytes: item.bytes, group: "locked", paths: [item.path], note: "永久移除",
  })) };
}
