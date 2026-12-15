import { useState, type Dispatch, type SetStateAction } from "react";
import {
  addEditorMedia, attachEditorSubtitle, chooseEditorImportFile, importEditorProject, ingestEditorMedia,
} from "../../../platform/nativeEditorMedia";
import type { ImportItem } from "../../../platform/nativeProjects";
import type { MediaAsset } from "../../../shared/multitrack";
import { isProjectFile, mediaExtensions, projectExtensions } from "../../projects/projectFiles";

const projectFilter = { name: "项目文件", extensions: projectExtensions };
const audioFilter = { name: "音视频素材", extensions: mediaExtensions };

type Options = {
  path: string;
  mainMode: boolean;
  refreshMainDocument(): Promise<void>;
  setAssets: Dispatch<SetStateAction<MediaAsset[]>>;
  setStatus(message: string): void;
  run(operation: () => Promise<void>): Promise<boolean>;
  enqueue(assetId: string, stream: number): Promise<unknown>;
  onPairedAssetAdded(asset: MediaAsset): void;
};

export function useEditorMediaImport({
  path, mainMode, refreshMainDocument, setAssets, setStatus, run, enqueue, onPairedAssetAdded,
}: Options) {
  const [addingMedia, setAddingMedia] = useState(false);

  async function submitMedia(_: string, items: ImportItem[], append: boolean) {
    await ingestEditorMedia(path, items, append);
    await refreshMainDocument();
    setAddingMedia(false);
  }

  async function importProject() {
    const source = await chooseEditorImportFile([projectFilter]);
    if (!source) return;
    await importEditorProject(path, source);
    await refreshMainDocument();
    setAddingMedia(false);
  }

  const importSubtitle = mainMode ? (asset: MediaAsset, stream: number) => void run(async () => {
    const input = await chooseEditorImportFile([{ name: "SRT 字幕", extensions: ["srt"] }]);
    if (!input) return;
    const updated = await attachEditorSubtitle(path, asset.id, stream, input);
    await refreshMainDocument();
    setAssets((current) => current.map((item) => item.id === updated.id ? updated : item));
    setStatus("已添加字幕");
    await enqueue(asset.id, stream);
  }) : undefined;

  function addMedia() {
    if (mainMode) { setAddingMedia(true); return; }
    void run(async () => {
      const input = await chooseEditorImportFile([
        { name: "音频或项目", extensions: [...audioFilter.extensions, ...projectFilter.extensions] },
        audioFilter, projectFilter,
      ]);
      if (!input) return;
      if (isProjectFile(input)) {
        await importEditorProject(path, input);
        return;
      }
      const added = await addEditorMedia(path, input);
      setAssets((previous) => previous.some((item) => item.id === added.id) ? previous : [...previous, added]);
      await enqueue(added.id, added.media.primaryStreamIndex);
      onPairedAssetAdded(added);
    });
  }

  return { addingMedia, addMedia, closeImport: () => setAddingMedia(false), submitMedia, importProject, importSubtitle };
}
