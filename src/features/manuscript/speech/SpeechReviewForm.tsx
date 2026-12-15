import { useEffect, useId, useRef, useState } from "react";
import "./SpeechReviewForm.css";
import { Check, PencilLine, ChevronLeft, ChevronRight, LoaderCircle, Play, Square } from "lucide-react";
import type { ReviewKey, SpeechIssueAccess, SpeechIssueFilter, SpeechReviewDecision, SpeechReviewDetail } from "./SpeechIssues";

type Props = {
  reviewKey: ReviewKey;
  access: SpeechIssueAccess;
  filter: SpeechIssueFilter;
  previous?: () => void;
  next?: () => void;
  close?: () => void;
  saved(): void;
};

export function SpeechReviewForm({ reviewKey, access, filter, previous, next, close, saved }: Props) {
  const [detail, setDetail] = useState<SpeechReviewDetail>();
  const [decision, setDecision] = useState<SpeechReviewDecision>("keep");
  const [draft, setDraft] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [reload, setReload] = useState(0);
  const [listening, setListening] = useState(false);
  const mounted = useRef(false);
  const choiceName = useId();
  const { chunkId, cueId } = reviewKey;
  const { detail: load, resolve, audition } = access;
  useEffect(() => {
    mounted.current = true;
    let current = true;
    void load?.({ chunkId, cueId }).then((value) => {
      if (!current) return;
      setDetail(value);
      setDraft(value.current ?? "");
      setDecision(value.current || filter.stage !== "transcribe" ? "keep" : value.candidate ? "accept" : "correct");
    }, (failure) => { if (current) setError(failure?.message ?? String(failure)); });
    return () => { current = false; mounted.current = false; };
  }, [load, chunkId, cueId, reload, filter.stage]);

  const canKeep = detail && (detail.current || filter.stage !== "transcribe");
  const canUseCandidate = detail?.canChange && detail.candidate;
  const canConfirm = decision === "keep" ? canKeep : decision === "accept" ? canUseCandidate : detail?.canChange && draft.trim();

  async function apply() {
    if (!detail || !resolve || saving || !canConfirm) return;
    setSaving(true);
    setError("");
    try {
      await resolve({ chunkId, cueId, decision, revision: detail.revision, text: decision === "correct" ? draft : undefined });
      if (mounted.current) saved();
    } catch (failure) {
      if (!mounted.current) return;
      setError(failure && typeof failure === "object" && "message" in failure ? String(failure.message) : String(failure));
      setSaving(false);
    }
  }

  const choices = [
    ...(canKeep ? [{ value: "keep" as const, label: detail?.current ? "当前正文" : "标为已核对", text: detail?.current }] : []),
    ...(canUseCandidate ? [{ value: "accept" as const, label: "转写候选", text: detail?.candidate }] : []),
    ...(detail?.canChange ? [{ value: "correct" as const, label: "手动修正" }] : []),
  ];
  return <form className="speech-review-card" onSubmit={(event) => { event.preventDefault(); void apply(); }}>
    <header className="speech-review-heading">
      <h4>核对片段</h4>
      {detail && <button className="speech-review-icon" type="button"
        aria-label={listening ? "停止试听" : "试听原音"} title={listening ? "停止试听" : "试听原音"}
        onClick={() => {
          if (listening) access.stopListening?.();
          else access.listen(filter, detail);
          setListening(!listening);
        }}>
        {listening ? audition?.url ? <Square size={11} fill="currentColor" /> : <LoaderCircle size={14} /> : <Play size={12} fill="currentColor" />}
      </button>}
      {close && <nav aria-label="待处理片段">
          <button className="speech-review-icon" type="button" aria-label="上一个待处理" title="上一个待处理"
            disabled={!previous || saving} onClick={previous}><ChevronLeft size={16} /></button>
          <button className="speech-review-icon" type="button" aria-label="下一个待处理" title="下一个待处理"
            disabled={!next || saving} onClick={next}><ChevronRight size={16} /></button>
        </nav>}
    </header>
    <div className="speech-review-body">
      {listening && (audition?.url
        ? <audio autoPlay src={audition.url} onEnded={() => { setListening(false); access.stopListening?.(); }} />
        : <p role={audition?.error ? "alert" : "status"}>{audition?.error ?? "正在准备原音…"}</p>)}
      {detail && <>
        <fieldset aria-label="核对结果" disabled={saving}>
          {choices.map(({ value, label, text }) => <div className="speech-review-option" key={value}>
            <label>
              <input type="radio" aria-label={label} name={choiceName} value={value} checked={decision === value} onChange={() => setDecision(value)} />
              <span className="speech-review-caption">
                {value === "correct" && <PencilLine size={14} aria-hidden />}
                {label}
                {decision === value && <Check className="speech-review-check" size={15} strokeWidth={2.5} aria-hidden />}
              </span>
              {text && <span className="speech-review-text">{text}</span>}
            </label>
            {value === "correct" && decision === value && <textarea autoFocus rows={3} aria-label="修正文稿"
              value={draft} onChange={(event) => setDraft(event.target.value)} />}
          </div>)}
        </fieldset>
        {!detail.canChange && detail.current && filter.stage === "transcribe" && <p>这段包含标记或大纲，可确认保留正文。</p>}
      </>}
      {!detail && !error && <p role="status">正在读取核对内容…</p>}
      {error && <p role="alert">{error} <button type="button" onClick={() => {
        setDetail(undefined);
        setError("");
        setReload((value) => value + 1);
      }}>重新读取</button></p>}
    </div>
    <footer className="speech-review-footer">
      {close && <button className="speech-review-later" type="button" onClick={close}>稍后处理</button>}
      <button className="speech-review-confirm" type="submit" disabled={!canConfirm || saving}>{saving ? "保存中…" : "确认"}</button>
    </footer>
  </form>;
}
