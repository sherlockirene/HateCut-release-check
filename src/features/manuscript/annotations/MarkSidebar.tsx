import { useMemo, useState } from "react";
import { ChevronDown } from "lucide-react";
import { findMarks, taxonomy, type Mark } from "./marks";
import { emotionLabels, groupEmotions } from "./emotions";
import type { Emotion, ManuscriptClip } from "../../../shared/workspace";

export function useMarkFilters(marks: Mark[], visible: string[], showMarks: boolean) {
  const [preset, setPreset] = useState("");
  const [origin, setOrigin] = useState<"" | Mark["origin"]>("");
  const hits = useMemo(() => findMarks(marks, visible, { preset: preset || undefined, origin: origin || undefined }),
    [marks, visible, preset, origin]);
  const labels = useMemo(() => new Map(taxonomy.types.map((kind) => [kind.code, kind.label])), []);
  const labelsByPiece = useMemo(() => {
    const result = new Map<string, string[]>();
    if (!showMarks) return result;
    for (const hit of hits) {
      const label = labels.get(hit.mark.type);
      if (!label) continue;
      for (const id of hit.ids) {
        const existing = result.get(id);
        if (existing) existing.push(label);
        else result.set(id, [label]);
      }
    }
    return result;
  }, [hits, labels, showMarks]);
  function reset() {
    setPreset("");
    setOrigin("");
  }
  return { preset, setPreset, origin, setOrigin, hits, labels, labelsByPiece, reset };
}

export function MarkSidebar({ filters, emotionGroups, chosen, clipOf, reveal }: {
  filters: ReturnType<typeof useMarkFilters>;
  emotionGroups: ReturnType<typeof groupEmotions>;
  chosen: string[];
  clipOf(id: string): ManuscriptClip;
  reveal(ids: string[]): void;
}) {
  const { preset, setPreset, origin, setOrigin, hits, labels } = filters;
  const [emotionFilter, setEmotionFilter] = useState<Emotion | "">("");
  const [emotionLimit, setEmotionLimit] = useState(30);
  const emotionMatches = useMemo(() => emotionGroups.filter(({ note }) => !emotionFilter || note.emotion === emotionFilter),
    [emotionGroups, emotionFilter]);
  return <>
    <section className="mark-panel" aria-label="标记筛选">
      <div className="mark-filters" role="group" aria-label="标记筛选条件">
        <div className="mark-filter-select">
          <select aria-label="用途" value={preset} onChange={(event) => setPreset(event.target.value)}>
            <option value="">全部标记</option>
            {taxonomy.presets.map((item) => <option key={item.code} value={item.code}>{item.label}</option>)}
          </select>
          <ChevronDown size={10} aria-hidden />
        </div>
        <div className="mark-filter-select">
          <select aria-label="来源" value={origin} onChange={(event) => setOrigin(event.target.value as "" | Mark["origin"])}>
            <option value="">全部来源</option>
            {taxonomy.origins.map((item) => <option key={item.code} value={item.code}>{item.label}</option>)}
          </select>
          <ChevronDown size={10} aria-hidden />
        </div>
      </div>
      <div className="mark-results">
        {hits.map(({ mark, ids }) => <button key={mark.id + ids[0]} aria-pressed={ids.length === chosen.length && ids.every((id) => chosen.includes(id))} onClick={() => reveal(ids)}>
          <strong>{labels.get(mark.type)}</strong><small>{mark.origin === "agent" ? "AI 示例" : "人工"}</small>
          <span>{ids.map((id) => clipOf(id).text).join("")}</span>
        </button>)}
        {!hits.length && <p>没有符合条件的标记。</p>}
      </div>
    </section>
    <section className="mark-panel" aria-label="情绪筛选">
      <header className="mark-emotion-header">
        <h2>情绪</h2>
        <div className="mark-filter-select">
          <select aria-label="情绪" value={emotionFilter} onChange={(event) => {
            setEmotionFilter(event.target.value as Emotion | "");
            setEmotionLimit(30);
          }}>
            <option value="">全部情绪</option>
            {Object.entries(emotionLabels).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
          <ChevronDown size={10} aria-hidden />
        </div>
      </header>
      <div className="mark-results">
        {emotionMatches.slice(0, emotionLimit).map(({ note, ids }) =>
          <button key={ids[0]} onClick={() => reveal(ids)}>
            <strong>{emotionLabels[note.emotion]}</strong>
            <span>{ids.map((id) => clipOf(id).text).join("")}</span>
          </button>)}
        {!emotionMatches.length && <p>没有符合条件的情绪标注。</p>}
        {emotionMatches.length > emotionLimit && <button onClick={() => setEmotionLimit((limit) => limit + 30)}>显示更多</button>}
      </div>
    </section>
  </>;
}
