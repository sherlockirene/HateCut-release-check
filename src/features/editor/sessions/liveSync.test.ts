import { expect, test } from "vitest";
import { mergeSnapshot, type LiveSnapshot } from "./liveSync";

const fixture: LiveSnapshot = {
  revision: 2, change: 10, data: { marks: [] } as unknown as LiveSnapshot["data"],
  draft: { order: ["a", "b"], deleted: [], moved: [], placements: {} },
  intents: [], canUndo: false, canRedo: false,
};

test("忽略晚到的旧响应", () => {
  expect(mergeSnapshot(fixture, { ...fixture, change: 9, revision: 1 })).toBe(fixture);
});

test("意向状态变化不会替换文稿，编辑变化则显示新版本", () => {
  const approved = mergeSnapshot(fixture, {
    ...fixture, change: 11, draft: { ...fixture.draft },
    intents: [{ id: 1, baseRevision: 2, title: "删除一处", status: "approved", operations: [] }],
  });
  expect(approved.draft).toBe(fixture.draft);
  expect(approved.intents[0].status).toBe("approved");
  const updated = mergeSnapshot(approved, {
    ...approved, change: 12, revision: 3, draft: { ...approved.draft, deleted: ["a"] },
  });
  expect(updated.draft.deleted).toEqual(["a"]);
});
