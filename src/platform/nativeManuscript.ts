import { invoke } from "@tauri-apps/api/core";
import type { MainSequenceDocument, ManuscriptFeed, mainTextTarget } from "../shared/mainSequence";
import type { StructureKind, TextDeleteSlice } from "../shared/multitrack";

type EditReceipt = { revision: number; change: number };
type DeleteTarget = TextDeleteSlice & { clipId?: string; wordId?: string };
// The native planner owns its targets. Return the whole plan unchanged.
type TextDeletePlan = { project: string; targets: unknown[]; text: string };
type JournalEdit =
  | ["apply_text_delete", { plan: TextDeletePlan }]
  | ["timeline_history", { revision: number; forward: boolean }];

export async function readMainDocument(path: string): Promise<MainSequenceDocument> {
  const value = await invoke<ArrayBuffer | number[] | MainSequenceDocument>("timeline_document", { path });
  if (value instanceof ArrayBuffer || Array.isArray(value)) {
    const bytes = Array.isArray(value) ? Uint8Array.from(value) : new Uint8Array(value);
    return JSON.parse(new TextDecoder().decode(bytes)) as MainSequenceDocument;
  }
  return value;
}

export function readManuscriptChanges(path: string, after: number) {
  return invoke<ManuscriptFeed>("timeline_changes", { path, after });
}

export function prepareTextDelete(path: string, selection: DeleteTarget[]) {
  return invoke<TextDeletePlan>("prepare_text_delete", { path, selection });
}

// Only operations with a persisted receipt may use this retry protocol.
// A lost reply is not proof that the native transaction failed.
export async function commitManuscriptEdit(path: string, ...[command, args]: JournalEdit) {
  const id = crypto.randomUUID();
  const submit = () => invoke<EditReceipt>(command, { ...args, path, operationId: id });
  const unknown = new Error("暂时无法确认这次编辑是否已保存。恢复连接后可核对正文与剪辑痕迹。");
  for (let attempt = 0; ; attempt++) {
    try { return await submit(); }
    catch (failure) {
      const code = failure && typeof failure === "object" && "code" in failure ? failure.code : undefined;
      if (code && code !== "PROJECT_IO") throw failure;
      const receipt = await invoke<EditReceipt | null>("timeline_operation", { path, id }).catch(() => { throw unknown; });
      if (receipt) return receipt;
      if (attempt > 0) throw unknown;
    }
  }
}

type TextTarget = NonNullable<ReturnType<typeof mainTextTarget>>;
type FrameRange = { start: number; end: number };
export type DesktopTimelineCommand =
  | { op: "delete_ranges"; ranges: FrameRange[] }
  | ({ op: "move_range"; before: number } & FrameRange)
  | { op: "restore_move"; moveId: string }
  | { op: "restore_delete"; deleteId: string; selection?: FrameRange }
  | { op: "insert_asset"; assetId: string; stream?: number; atFrame: number }
  | { op: "add_mark"; kind: string; origin: "user" | "agent"; note?: string; targets: TextTarget[] }
  | { op: "correct_text"; target: TextTarget; through: TextTarget; expected: string; text: string }
  | { op: "set_structure"; target: TextTarget; structure: StructureKind };

export type VersionedTimelineEdit = { path: string; revision: number; command: DesktopTimelineCommand };

export function writeTimelineEdit(request: VersionedTimelineEdit) {
  return invoke<{ revision: number }>("timeline_edit", request);
}
