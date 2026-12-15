import { useCallback, useMemo } from "react";
import type { SpeechPage } from "../../../shared/speechPages";
import type { Workspace } from "../../../shared/workspace";
import type { TranscriptBlock } from "./transcriptProjection";
import type { Mark } from "../annotations/marks";
import { sourceId } from "./article";
import { runs, type Place } from "./manuscriptUnits";
import { editTraceId } from "../traces/traceEntries";
import { groupEmotions } from "../annotations/emotions";
import { useMarkFilters } from "../annotations/MarkSidebar";

const rendered = new WeakMap<SpeechPage, TranscriptBlock>();
const labels = new WeakMap<SpeechPage, ReturnType<typeof groupEmotions>>();
function pageBlock(page: SpeechPage) {
  const previous = rendered.get(page);
  if (previous) return previous;
  const block = { id: page.rows[0].word.id,
    pieces: page.rows.map(({ word }) => ({ id: word.id, text: word.text, removed: false, moved: false })) };
  rendered.set(page, block);
  return block;
}

function pageEmotions(pages: SpeechPage[]) {
  const groups: ReturnType<typeof groupEmotions> = [];
  let connects = false;
  for (const page of pages) {
    let notes = labels.get(page);
    if (!notes) {
      const clips = new Map(page.rows.filter(({ clip }) => clip.emotion).map(({ clip }) => [clip.id, clip.emotion]));
      notes = clips.size ? groupEmotions(page.rows.map(row => row.word.id), id => clips.get(id), new Set()) : [];
      labels.set(page, notes);
    }
    const prior = groups[groups.length - 1];
    const next = notes[0];
    if (connects && page.rows[0].clip.emotion && prior && next &&
        prior.note.id === next.note.id && prior.note.occurrence === next.note.occurrence) {
      groups[groups.length - 1] = { ...prior, ids: prior.ids.concat(next.ids) };
      groups.push(...notes.slice(1));
    } else groups.push(...notes);
    connects = Boolean(page.rows[page.rows.length - 1].clip.emotion);
  }
  return groups;
}

function tracePieces(traces: NonNullable<Workspace["editTraces"]>["trailing"], anchor: string): NonNullable<TranscriptBlock["pieces"]> {
  const labels = { delete: "已删除", move: "移入", move_origin: "移出", delete_partial: "音频剪口", insert: "插入素材" };
  return traces.map((trace, index) => {
    const moveEnd = trace.kind === "move_origin" ? "origin" : "destination";
    const peer = moveEnd === "origin" ? trace.peerFrame : trace.fromFrame;
    const move = trace.moveId && peer !== undefined ? { id: trace.moveId, end: moveEnd, canRestore: trace.canRestore ?? false } as const : undefined;
    return {
      id: move ? `${move.id}:${move.end}` : `trace:${anchor}:${index}`,
      text: trace.kind === "delete" ? trace.text : labels[trace.kind],
      trace: trace.kind,
      traceId: editTraceId(trace),
      removed: trace.kind === "delete",
      moved: false,
      cut: trace.kind === "delete" ? labels.delete : trace.text,
      move,
      deletion: trace.deleteId ? { id: trace.deleteId, canRestore: trace.canRestore ?? false } : undefined,
    };
  });
}

export function useManuscriptProjection({ workspace, edit, view, showMarks, removedWords, marks, hasTrack, time }: {
  workspace: Workspace;
  edit: { order: string[]; deleted: string[]; moved: string[]; placements: Record<string, ReturnType<Place>> };
  view: "edit" | "source";
  showMarks: boolean;
  removedWords?: ReadonlySet<string>;
  marks: Mark[];
  hasTrack: boolean;
  time(seconds: number): string;
}) {
  const { groups, order: sourceOrder, clipMap, paragraphs, editTraces } = workspace;
  const clipOf = useCallback((id: string) => clipMap.get(sourceId(id))!, [clipMap]);
  const order = view === "edit" ? edit.order : sourceOrder;
  const place = useCallback<Place>((id) => (view === "edit" ? edit.placements[id] : undefined) ??
    { chapter: clipOf(id).group, paragraph: paragraphs.get(sourceId(id))! }, [edit.placements, view, clipOf, paragraphs]);
  const plain = view === "source" && hasTrack && !removedWords?.size && !marks.length ? workspace.speech : undefined;
  const visible = useMemo(() => plain ? order : order.filter((id) => !clipOf(id).untranscribed &&
    (showMarks || (!removedWords?.has(id) && (view === "source" || !edit.deleted.includes(id))))),
    [order, view, showMarks, edit.deleted, clipOf, removedWords, plain]);
  const emotionGroups = useMemo(() => plain ? pageEmotions(plain.pages) : groupEmotions(visible, (id) => clipOf(id).emotion,
    new Set(view === "edit" ? [...edit.deleted, ...(removedWords ?? [])] : [])),
  [visible, clipOf, view, edit.deleted, removedWords, plain]);
  const emotionNotes = useMemo(() => new Map(emotionGroups.map(({ ids, note }) => [ids[ids.length - 1], note])), [emotionGroups]);
  const filters = useMarkFilters(marks, visible, showMarks);
  const { labelsByPiece } = filters;
  const blocks = useMemo<TranscriptBlock[]>(() => {
    if (plain) return plain.pages.map(pageBlock);
    const body = runs(visible, "chapter", place).flatMap((chapter) => [
      ...((!hasTrack || groups[place(chapter[0]).chapter].level) ? [{
        id: chapter[0], heading: groups[place(chapter[0]).chapter].label,
        level: groups[place(chapter[0]).chapter].level, timestamp: time(clipOf(chapter[0]).start),
      }] : []),
      ...runs(chapter, "paragraph", place).map((paragraph) => ({
        id: paragraph[0],
        pieces: paragraph.flatMap((id) => [
          ...(showMarks && editTraces ? tracePieces(editTraces.before.get(id) ?? [], id) : []),
          {
            id,
            text: clipOf(id).text,
            removed: (view === "edit" && edit.deleted.includes(id)) || Boolean(removedWords?.has(id)),
            moved: view === "edit" && showMarks && edit.moved.includes(id),
            risk: clipOf(id).risk,
            cut: showMarks ? clipOf(id).cut?.label : undefined,
            label: labelsByPiece.get(id)?.join("、"),
          },
        ]),
      })),
    ]);
    if (showMarks && editTraces?.trailing.length) {
      body.push({ id: "trailing-edit-traces", pieces: tracePieces(editTraces.trailing, "end") });
    }
    return body;
  }, [editTraces, edit.deleted, edit.moved, removedWords, labelsByPiece, place, showMarks, view, visible, clipOf, groups, hasTrack, time, plain]);

  const wordTiming = useMemo(() => {
    if (plain) return { characters: plain.cues.length - plain.untimed.length, cues: plain.untimed.length };
    let characters = 0;
    let cues = 0;
    for (const clip of clipMap.values()) {
      if (clip.untranscribed) continue;
      if (clip.characterTimed) characters++;
      else cues++;
    }
    return { characters, cues };
  }, [clipMap, plain]);
  return { order, place, clipOf, visible, blocks, filters, emotionGroups, emotionNotes, wordTiming };
}
