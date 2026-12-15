import { useCallback, useRef, useState } from "react";
import type { ManuscriptClip, ManuscriptGroup } from "../../../shared/workspace";
import type { StructureKind } from "../../../shared/multitrack";
import type { Place } from "../document/manuscriptUnits";
import { contentIssue, taxonomy, type Mark } from "./marks";
import { sourceId } from "../document/article";

export function manualMark(serial: { current: number }, marks: Mark[], chosen: string[], markType: string, markNote: string): Mark {
  let id: string;
  do { id = `manual-${serial.current++}`; } while (marks.some((mark) => mark.id === id));
  return {
    id, type: markType, origin: "user",
    anchor: { scope: "source", ids: [...new Set(chosen.map(sourceId))] },
    note: markNote.trim(),
  };
}

export function useManuscriptAnnotation({ chosen, clipOf, order, groups, place, marks, canMark, onSourceMark, saveMark, onMarkSaved,
  onSourceStructure, onCorrectText, dismissSelection, setNotice }: {
  chosen: string[];
  clipOf(id: string): ManuscriptClip;
  order: string[];
  groups: ManuscriptGroup[];
  place: Place;
  marks: Mark[];
  canMark: boolean;
  onSourceMark?: (mark: Mark) => Promise<void>;
  saveMark(mark: Mark): Promise<boolean> | void;
  onMarkSaved(): void;
  onSourceStructure?(id: string, entry: StructureKind): Promise<void>;
  onCorrectText?(ids: readonly string[], expected: string, text: string): Promise<void>;
  dismissSelection(): void;
  setNotice(message: string): void;
}) {
  const first = chosen[0];
  const focusCorrection = useCallback((field: HTMLTextAreaElement | null) => { field?.focus(); }, []);
  const [correction, setCorrection] = useState<{ expected: string; text: string }>();
  const [correctionError, setCorrectionError] = useState("");
  const [savingCorrection, setSavingCorrection] = useState(false);
  const [markType, setMarkType] = useState("");
  const [markNote, setMarkNote] = useState("");
  const [markError, setMarkError] = useState("");
  const [savingMark, setSavingMark] = useState(false);
  const [structure, setStructure] = useState<{ anchor: string; kind: string; title: string; existing: boolean }>();
  const [structureError, setStructureError] = useState("");
  const [savingStructure, setSavingStructure] = useState(false);
  const markSerial = useRef(1);

  function openHeading(id: string, level?: 1 | 2 | 3) {
    const group = groups[place(id).chapter];
    const editing = Boolean(group.level && order.find((key) => place(key).chapter === group.id) === id);
    dismissSelection();
    setStructureError("");
    setStructure({ anchor: id, existing: editing, kind: String(level ?? (editing ? group.level : 1)), title: editing ? group.label : "" });
  }

  async function addMark() {
    if (!chosen.length || savingMark) return;
    const issue = contentIssue(markType, markNote);
    if (issue) {
      setMarkError(issue);
      return;
    }
    const mark = manualMark(markSerial, marks, chosen, markType, markNote);
    if (onSourceMark) {
      setSavingMark(true);
      try {
        await onSourceMark(mark);
      } catch (failure) {
        setMarkError(typeof failure === "object" && failure && "message" in failure ? String(failure.message) : "保存标记失败，请重试。");
        return;
      } finally {
        setSavingMark(false);
      }
    } else {
      const saved = saveMark(mark);
      if (saved && !await saved) return;
    }
    setMarkType("");
    setMarkNote("");
    setMarkError("");
    onMarkSaved();
    setNotice("已添加人工标记");
  }

  async function saveStructure() {
    if (!structure || !onSourceStructure || savingStructure) return;
    const entry: StructureKind = structure.kind === "paragraph" || structure.kind === "remove"
      ? { kind: structure.kind }
      : { kind: "heading", level: Number(structure.kind) as 1 | 2 | 3, title: structure.title.trim() };
    setSavingStructure(true);
    setStructureError("");
    try {
      await onSourceStructure(structure.anchor, entry);
      setStructure(undefined);
      setNotice("已更新文稿结构");
    } catch (failure) {
      setStructureError(typeof failure === "object" && failure && "message" in failure ? String(failure.message) : "保存结构失败，请重试。");
    } finally {
      setSavingStructure(false);
    }
  }

  function closeForms() {
    setMarkType("");
    setCorrection(undefined);
  }

  const buttons = <>
    {onCorrectText && <button type="button" aria-expanded={Boolean(correction)} disabled={savingCorrection}
      onClick={() => {
        const text = chosen.map((id) => clipOf(id).text).join("");
        setCorrection(correction ? undefined : { expected: text, text });
        setCorrectionError("");
        setMarkType("");
      }}>修正文稿</button>}
    {canMark && <button onClick={() => { setMarkType(markType ? "" : "quote"); setMarkError(""); setCorrection(undefined); }} disabled={!chosen.length || savingMark}>加标记</button>}
    {onSourceStructure && first && ([1, 2, 3] as const).map((level) => <button key={level} disabled={savingStructure}
      aria-label={`添加${level}级标题`} title={`添加${level}级标题`} onClick={() => openHeading(first, level)}>H{level}</button>)}
    {onSourceStructure && first && <button disabled={savingStructure} onClick={async () => {
      setSavingStructure(true);
      try {
        await onSourceStructure(first, { kind: "paragraph" });
        dismissSelection();
        setNotice("已设置段落起点");
      } catch (failure) {
        setNotice(typeof failure === "object" && failure && "message" in failure ? String(failure.message) : "保存段落失败，请重试。");
      } finally {
        setSavingStructure(false);
      }
    }}>分段</button>}
  </>;
  const forms = <>
    {correction && onCorrectText && <form className="mark-form text-correction" onSubmit={async (event) => {
      event.preventDefault();
      if (savingCorrection || !correction.text.trim() || correction.text === correction.expected) return;
      setSavingCorrection(true);
      setCorrectionError("");
      try {
        await onCorrectText(chosen, correction.expected, correction.text);
        dismissSelection();
        setNotice("文稿已修正");
      } catch (failure) {
        setCorrectionError(typeof failure === "object" && failure && "message" in failure
          ? String(failure.message) : "文稿未保存，请重试。");
      } finally {
        setSavingCorrection(false);
      }
    }}>
      <label>校正覆盖的文字
        <textarea aria-label="校正文字" ref={focusCorrection}
          value={correction.text} rows={3} disabled={savingCorrection}
          onChange={(event) => setCorrection({ ...correction, text: event.target.value })} />
      </label>
      <button type="submit" disabled={savingCorrection || !correction.text.trim() || correction.text === correction.expected}>保存修正</button>
      <button type="button" disabled={savingCorrection} onClick={() => setCorrection(undefined)}>取消</button>
      {correctionError && <p role="alert">{correctionError}</p>}
    </form>}
    {markType && <form className="mark-form" onSubmit={(event) => { event.preventDefault(); addMark(); }}>
      <label>类型<select aria-label="类型" value={markType} onChange={(event) => { setMarkType(event.target.value); setMarkError(""); }}>
        {taxonomy.types.filter(({ category }) => category === "content").map((item) => <option value={item.code} key={item.code}>{item.label}</option>)}
      </select></label>
      <label>说明<input aria-label="说明" value={markNote} onChange={(event) => setMarkNote(event.target.value)} /></label>
      <button type="submit" disabled={savingMark}>保存标记</button><button type="button" disabled={savingMark} onClick={() => setMarkType("")}>取消</button>
      {markError && <p role="alert">{markError}</p>}
    </form>}
  </>;
  const headingEditor = structure && <form className="inline-heading" onSubmit={(event) => { event.preventDefault(); void saveStructure(); }}
    onKeyDown={(event) => { if (event.key === "Escape") setStructure(undefined); }}>
    <select aria-label="标题级别" value={structure.kind} onChange={(event) => setStructure({ ...structure, kind: event.target.value })}>
      <option value="1">H1</option><option value="2">H2</option><option value="3">H3</option>
      <option value="paragraph">段落</option>{structure.existing && <option value="remove">移除标题</option>}
    </select>
    <button type="button" aria-label="提升标题级别" disabled={Number(structure.kind) <= 1 || Number.isNaN(Number(structure.kind))}
      onClick={() => setStructure({ ...structure, kind: String(Number(structure.kind) - 1) })}>−</button>
    <button type="button" aria-label="降低标题级别" disabled={Number(structure.kind) >= 3 || Number.isNaN(Number(structure.kind))}
      onClick={() => setStructure({ ...structure, kind: String(Number(structure.kind) + 1) })}>+</button>
    {structure.kind !== "paragraph" && structure.kind !== "remove" && <input aria-label="标题文字" placeholder="输入标题" required
      value={structure.title} onChange={(event) => setStructure({ ...structure, title: event.target.value })} />}
    <button type="submit" disabled={savingStructure}>保存</button><button type="button" onClick={() => setStructure(undefined)}>取消</button>
    {structureError && <span role="alert">{structureError}</span>}
  </form>;

  return {
    buttons, forms, headingEditor, headingAnchor: structure?.anchor, openHeading, closeForms,
    editing: Boolean(structure || markType || correction),
    reset() { setStructure(undefined); closeForms(); },
  };
}
