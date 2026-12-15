type Version = { id: number; parentId: number | null };

export type VersionNode<T extends Version> = {
  item: T;
  children: VersionNode<T>[];
  missingParent: boolean;
};

export function snapshotTree<T extends Version>(items: T[]): VersionNode<T>[] {
  const nodes = new Map(items.map(item => [
    item.id, { item, children: [], missingParent: false } satisfies VersionNode<T>,
  ] as [number, VersionNode<T>]));
  const roots: VersionNode<T>[] = [];
  for (const node of nodes.values()) {
    const parentId = node.item.parentId;
    // A parent is always saved before its child.
    const parent = parentId !== null && parentId < node.item.id ? nodes.get(parentId) : undefined;
    if (parent) parent.children.push(node);
    else {
      node.missingParent = parentId !== null && parentId !== undefined;
      roots.push(node);
    }
  }
  return roots;
}
