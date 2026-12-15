import { useId, useMemo, useState, type DragEvent } from "react";
import { ChevronRight, GripVertical } from "lucide-react";
import { buildOutline, type OutlineNode } from "../../../shared/multitrack";

import { runs, unitAt, type Place } from "../document/manuscriptUnits";
import type { ManuscriptGroup } from "../../../shared/workspace";

type OutlineActions = { navigate(id: number): void; active?: number;
  rename(id: number): void; start(event: DragEvent, id: number): void; over(event: DragEvent, id: number): void;
  drop(event: DragEvent, id: number): void; end(): void; movable: boolean; target?: number };

function ManuscriptOutline({ nodes, listId, hidden, ...actions }: OutlineActions & {
  nodes: OutlineNode[]; listId?: string; hidden?: boolean;
}) {
  return <ul className="manuscript-outline" id={listId} hidden={hidden}>
    {nodes.map((node) => <ManuscriptOutlineItem key={node.id} node={node} actions={actions} />)}
  </ul>;
}

function ManuscriptOutlineItem({ node, actions }: { node: OutlineNode; actions: OutlineActions }) {
  const [expanded, setExpanded] = useState(true);
  const childrenId = useId();
  const hasChildren = node.children.length > 0;
  return <li>
    <div className={`outline-entry ${actions.target === node.id ? "drop-before" : ""}`} data-level={node.level}
      onDragOver={node.placeholder ? undefined : (event) => actions.over(event, node.id)}
      onDrop={node.placeholder ? undefined : (event) => actions.drop(event, node.id)}>
      {hasChildren && <button type="button" className="outline-disclosure" aria-controls={childrenId}
        aria-expanded={expanded} aria-label={`${expanded ? "折叠" : "展开"}「${node.label}」`}
        onClick={() => setExpanded(!expanded)}>
        <ChevronRight size={13} aria-hidden="true" />
      </button>}
      {node.placeholder ? <span className="outline-title outline-unassigned">{node.label}</span>
        : <button type="button" className="outline-title" title={node.summary ?? undefined}
          aria-current={actions.active === node.id ? "location" : undefined} onClick={() => actions.navigate(node.id)}
          onDoubleClick={() => actions.rename(node.id)}>{node.label}</button>}
      {actions.movable && <span className="grip outline-grip" draggable={!node.placeholder}
        onDragStart={(event) => actions.start(event, node.id)} onDragEnd={actions.end} title="拖动章节" aria-label="拖动章节">
        <GripVertical size={13} aria-hidden="true" />
      </span>}
    </div>
    {hasChildren && <ManuscriptOutline nodes={node.children} listId={childrenId} hidden={!expanded} {...actions} />}
  </li>;
}

export function OutlineSidebar({ groups, visible, order, place, first, source, canMove, editing, drop,
  rename, reveal, chapterIds, startDrag, dragOver, dropAt, clearDrop, finishDrag }: {
  groups: ManuscriptGroup[];
  visible: string[];
  order: string[];
  place: Place;
  first?: string;
  source: boolean;
  canMove: boolean;
  editing: boolean;
  drop: string;
  rename?(id: string): void;
  reveal(ids: string[]): void;
  chapterIds(id: string): string[];
  startDrag(event: DragEvent, ids: string[], grain: "chapter"): void;
  dragOver(event: DragEvent, key: string, before?: string): void;
  dropAt(event: DragEvent, before: string): void;
  clearDrop(): void;
  finishDrag(): void;
}) {
  const outline = useMemo(() => buildOutline(groups), [groups]);
  function chapterAnchor(group: number) {
    return order.find((id) => place(id).chapter === group && visible.includes(id));
  }
  function navigate(group: number) {
    const id = visible.find((key) => place(key).chapter === group);
    if (id) reveal(unitAt(order, id, "chapter", place));
  }
  return (
    <nav aria-label="文稿大纲">
      {source ? (outline.length ? <ManuscriptOutline nodes={outline} navigate={navigate} active={first ? place(first).chapter : undefined}
        movable={canMove} target={drop.startsWith("outline-") ? Number(drop.slice(8)) : undefined}
        rename={(group) => { const id = chapterAnchor(group); if (id) rename?.(id); }}
        start={(event, group) => { const id = chapterAnchor(group); if (id) startDrag(event, chapterIds(id), "chapter"); }}
        over={(event, group) => dragOver(event, `outline-${group}`, chapterAnchor(group))}
        drop={(event, group) => { const id = chapterAnchor(group); if (id) dropAt(event, id); }}
        end={finishDrag} />
        : <p className="sidebar-empty">选择正文添加标题，或在正文按回车。</p>) : (
        <ul className="manuscript-outline">
          {runs(visible, "chapter", place).map((chapter) => {
            const group = groups[place(chapter[0]).chapter];
            return <li key={chapter[0]} className={`outline-entry ${drop === chapter[0] ? "drop-before" : ""}`}
              data-level={group.level ?? 1}
              onDragOver={(event) => dragOver(event, chapter[0], chapter[0])}
              onDragLeave={clearDrop}
              onDrop={(event) => dropAt(event, chapter[0])}>
              <button type="button" className="outline-title"
                aria-current={first && place(first).chapter === group.id ? "location" : undefined}
                onClick={() => navigate(group.id)}>{group.label}</button>
              {editing && <span className="grip outline-grip" draggable aria-label="拖动章节" title="拖动章节"
                onDragStart={(event) => startDrag(event, unitAt(order, chapter[0], "chapter", place), "chapter")}>
                <GripVertical size={13} aria-hidden="true" />
              </span>}
            </li>;
          })}
        </ul>
      )}
    </nav>
  );
}
