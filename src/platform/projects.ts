import type { MediaCache } from "../features/projects/import/importMedia";
import type { Draft } from "../features/editor/sessions/liveSync";
import type { Mark } from "../features/manuscript/annotations/marks";

export type ProjectEntry = { id: string; name: string; updated: number; linked?: boolean; storageId?: string | null; cacheBytes?: number; cacheAvailable?: boolean; retainPlayback?: boolean };
export type SavedEdit = { history: Draft[]; revision: number; marks: Mark[] };

type Subtitle = { name: string; file: Blob };
export type SourceProject = { path: string; stream: number };
type Media = { audio: Blob; subtitle?: Subtitle; sourceProject?: SourceProject };

let connection: Promise<IDBDatabase> | undefined;
function database() {
  connection ??= new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open("podcast-editor-projects", 1);
    request.onupgradeneeded = () => {
      for (const store of ["projects", "media", "edits", "cache"]) request.result.createObjectStore(store);
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  }).catch((error: unknown) => {
    connection = undefined;
    throw error;
  });
  return connection;
}

function value<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

async function transaction<T>(stores: string[], mode: IDBTransactionMode, run: (tx: IDBTransaction) => T | Promise<T>) {
  const tx = (await database()).transaction(stores, mode);
  const done = new Promise<void>((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onabort = () => reject(tx.error ?? new Error("项目事务已取消。"));
    tx.onerror = () => reject(tx.error ?? new Error("无法写入项目。"));
  });
  const [result] = await Promise.all([run(tx), done]);
  return result;
}

export function listProjects(): Promise<ProjectEntry[]> {
  return transaction(["projects"], "readonly", (tx) => value(tx.objectStore("projects").getAll()));
}

export function createProject(name: string, audio: Blob, subtitle?: Subtitle, cache?: MediaCache, sourceProject?: SourceProject) {
  const id = crypto.randomUUID();
  return transaction(["projects", "media", "cache"], "readwrite", (tx) => {
    tx.objectStore("projects").add({ id, name, updated: Date.now() } satisfies ProjectEntry, id);
    tx.objectStore("media").add({ audio, subtitle, sourceProject } satisfies Media, id);
    if (cache) tx.objectStore("cache").add(cache, id);
    return id;
  });
}

export function readProject(id: string) {
  return transaction(["projects", "media", "edits", "cache"], "readonly", async (tx) => {
    const [entry, media, edit, cache] = await Promise.all([
      value<ProjectEntry | undefined>(tx.objectStore("projects").get(id)),
      value<Media | undefined>(tx.objectStore("media").get(id)),
      value<SavedEdit | undefined>(tx.objectStore("edits").get(id)),
      value<MediaCache | undefined>(tx.objectStore("cache").get(id)),
    ]);
    if (!entry || !media) throw new Error("找不到项目或它的素材。");
    return { project: { ...entry, ...media }, edit, cache };
  });
}

export function writeEdit(id: string, edit: SavedEdit) {
  return transaction(["projects", "edits"], "readwrite", (tx) => {
    const projects = tx.objectStore("projects");
    const request = projects.get(id);
    // Schedule writes in the request event so the transaction stays active in WebKit.
    return new Promise<void>((resolve, reject) => {
      request.onsuccess = () => {
        const project = request.result as ProjectEntry | undefined;
        if (!project) { reject(new Error("找不到项目。")); return; }
        projects.put({ ...project, updated: Date.now() }, id);
        tx.objectStore("edits").put(edit, id);
        resolve();
      };
      request.onerror = () => reject(request.error);
    });
  });
}

export function touchProject(id: string) {
  return transaction(["projects"], "readwrite", (tx) => {
    const projects = tx.objectStore("projects");
    const request = projects.get(id);
    request.onsuccess = () => {
      const entry = request.result as ProjectEntry | undefined;
      if (entry) projects.put({ ...entry, updated: Date.now() }, id);
    };
  });
}

export function clearProjectCache(id: string) {
  return transaction(["cache"], "readwrite", (tx) => value(tx.objectStore("cache").delete(id)));
}

export function writeProjectCache(id: string, cache: MediaCache) {
  return transaction(["cache"], "readwrite", (tx) => value(tx.objectStore("cache").put(cache, id)));
}

export function deleteProject(id: string) {
  const stores = ["projects", "media", "edits", "cache"];
  return transaction(stores, "readwrite", (tx) => Promise.all(stores.map((store) => value(tx.objectStore(store).delete(id)))));
}
