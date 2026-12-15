import "fake-indexeddb/auto";
import { expect, test } from "vitest";
import { createProject, listProjects, readProject, writeEdit, clearProjectCache, deleteProject } from "./projects";

test("重开恢复编辑，清缓存保留素材和编辑，删除仅影响选定项目", async () => {
  const audio = new Blob(["audio"]);
  const text = new Blob(["subtitle"]);
  const a = await createProject("a.wav", audio, { name: "a.srt", file: text }, { draft: "cached" });
  const b = await createProject("b.wav", audio);
  const state = { history: [{ order: ["cue"], deleted: ["cue"], moved: [], placements: {} }], revision: 0, marks: [] };
  await writeEdit(a, state);
  expect((await listProjects()).map((item) => item.id)).toEqual(expect.arrayContaining([a, b]));
  expect(await readProject(a)).toMatchObject({ edit: state, cache: { draft: "cached" } });
  await clearProjectCache(a);
  await clearProjectCache(a);
  const reopened = await readProject(a);
  expect(reopened.cache).toBeUndefined();
  expect(reopened.project.audio.size).toBe(audio.size);
  expect(reopened.project.subtitle?.file.size).toBe(text.size);
  expect(reopened.edit).toEqual(state);
  await deleteProject(a);
  await expect(readProject(a)).rejects.toThrow("找不到项目");
  expect((await listProjects()).map((item) => item.id)).toEqual([b]);
  await expect(writeEdit(a, state)).rejects.toThrow("找不到项目");
});

test("配套字幕项目重新打开时保留源项目路径与字幕原先对应的音轨", async () => {
  const source = { path: "/Projects/Tracks/project.sqlite", stream: 2 };
  const id = await createProject("采访.mkv", new Blob(["media"]), { name: "采访.srt", file: new Blob(["cue"]) }, undefined, source);
  expect((await readProject(id)).project.sourceProject).toEqual(source);
  await clearProjectCache(id);
  expect((await readProject(id)).project.sourceProject).toEqual(source);
  await deleteProject(id);
});
