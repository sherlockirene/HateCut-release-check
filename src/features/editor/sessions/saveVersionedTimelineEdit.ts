import {
  writeTimelineEdit, type VersionedTimelineEdit,
} from "../../../platform/nativeManuscript";

export async function saveVersionedTimelineEdit(request: VersionedTimelineEdit, retryState: (retrying: boolean) => void) {
  try {
    return await writeTimelineEdit(request);
  } catch (failure) {
    // The store may rebase certain writes, but this retry is only for a busy
    // database. Do not silently replace the selected base revision.
    if (!failure || typeof failure !== "object" || !("code" in failure) || failure.code !== "PROJECT_BUSY" ||
        !["add_mark", "set_structure"].includes(request.command.op)) throw failure;
    retryState(true);
    try {
      await new Promise<void>((resolve) => window.setTimeout(resolve, 250));
      return await writeTimelineEdit(request);
    } finally {
      retryState(false);
    }
  }
}
