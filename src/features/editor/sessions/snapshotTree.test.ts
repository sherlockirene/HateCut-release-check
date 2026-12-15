import { expect, it } from "vitest";
import { snapshotTree } from "./snapshotTree";

it("keeps branches and identifies snapshots whose source was deleted", () => {
  const nodes = snapshotTree([
    { id: 5, parentId: 1 },
    { id: 4, parentId: 3 },
    { id: 3, parentId: 1 },
    { id: 2, parentId: 99 },
    { id: 1, parentId: null },
  ]);
  const root = nodes.find(node => node.item.id === 1);
  expect(root?.children.map(node => node.item.id)).toEqual([5, 3]);
  expect(root?.children[1].children[0].item.id).toBe(4);
  expect(nodes.find(node => node.item.id === 2)?.missingParent).toBe(true);
});
