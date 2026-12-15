import { useEffect, useRef, useState } from "react";
import { Headphones } from "lucide-react";
import { SpeechReviewPopover } from "./SpeechReviewPopover";
import { SpeechReviewForm } from "./SpeechReviewForm";
import type {
  ReviewKey, ReviewRequest, SpeechIssueFilter, SpeechIssuePage,
  SpeechIssueTarget, SpeechReviewDetail,
} from "../../../shared/speechReview";

export type {
  ReviewKey, SpeechIssueFilter, SpeechIssueState, SpeechIssueTarget, SpeechReviewDecision, SpeechReviewDetail,
} from "../../../shared/speechReview";

export type SpeechIssueAccess = {
  detail?(key: ReviewKey): Promise<SpeechReviewDetail>;
  resolve?(request: ReviewRequest): Promise<void>;
  load(filter: SpeechIssueFilter, offset: number): Promise<SpeechIssuePage>;
  anchor?(filter: SpeechIssueFilter, target: SpeechIssueTarget): HTMLElement | null;
  position?(filter: SpeechIssueFilter, target: SpeechIssueTarget): number | undefined;
  locate(filter: SpeechIssueFilter, target: SpeechIssueTarget): boolean;
  canLocate(filter: SpeechIssueFilter, target: SpeechIssueTarget): boolean;
  listen(filter: SpeechIssueFilter, target: SpeechIssueTarget): void;
  audition?: { url?: string; error?: string };
  stopListening?(): void;
};

const pageSize = 20;

function timestamp(us: number) {
  const seconds = Math.floor(us / 1_000_000);
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map((value) => String(value).padStart(2, "0")).join(":");
}

function preciseTimestamp(us: number) {
  return timestamp(us) + "." + String(Math.floor(us / 1000) % 1000).padStart(3, "0");
}

export function issueSummary(filter: SpeechIssueFilter, reason: string) {
  if (filter.stage === "transcribe" && /接缝|截断/.test(reason)) return "接缝差异";
  if (filter.stage === "punctuate" && /改动了原字/.test(reason)) return "原文变化";
  if (/未配置|未安装/.test(reason)) return "模型未配置";
  if (/提前退出/.test(reason)) return "模型退出";
  if (/超时/.test(reason)) return "处理超时";
  if (/源素材已改变/.test(reason)) return "素材变化";
  if (/超出|越界/.test(reason)) return "时间越界";
  if (/字序|顺序/.test(reason)) return "字序异常";
  if (/缺失|缺少|空结果/.test(reason)) return "结果缺失";
  return filter.state === "failed" ? "处理失败" : "待核对";
}

export function SpeechIssueCard({ filter, target, reason, available, selected, onOpen }: {
  filter: SpeechIssueFilter; target: SpeechIssueTarget; reason: string;
  available: boolean; selected: boolean; onOpen(): void;
}) {
  const excerpt = target.text?.trim();
  const candidate = filter.stage === "transcribe" && excerpt;
  const interval = preciseTimestamp(target.startUs) + " – " + preciseTimestamp(target.endUs);
  return <button type="button" className="speech-issue-entry" aria-pressed={selected}
    aria-expanded={selected} aria-description={reason || undefined} onClick={onOpen}>
    <span className="speech-issue-meta">
      <span className="speech-issue-time" title={interval}>{timestamp(target.startUs)}</span>
      <span className="speech-issue-tag" title={reason || "未记录具体原因"}>{issueSummary(filter, reason)}</span>
      {!available && <Headphones size={13} aria-label="核对原音" />}
    </span>
    {filter.state === "failed" && <span className="speech-issue-excerpt">{reason || "此片段未记录具体原因。"}</span>}
    {candidate && <span className="speech-issue-excerpt"><small>默认</small>{target.current?.trim() || "暂无正文"}</span>}
    <span className="speech-issue-excerpt">
      {candidate && <small>候选</small>}
      {excerpt || (filter.stage === "transcribe" ? "暂无转写文字，点击试听原音" : "点击查看原音片段")}
    </span>
  </button>;
}

export function SpeechIssues({ filter, label, expected, access, close, host, active, activate }: {
  filter: SpeechIssueFilter; label: string; expected: string; access: SpeechIssueAccess; close?(): void;
  host?: HTMLElement | null; active?: boolean; activate?(): void;
}) {
  const [offset, setOffset] = useState(0);
  const [result, setResult] = useState<{ offset: number; expected: string; page?: SpeechIssuePage }>();
  const [selection, setSelection] = useState<{ key: ReviewKey; at: number; next?: boolean }>();
  const [message, setMessage] = useState("");
  const [retry, setRetry] = useState(0);
  const heading = useRef<HTMLHeadingElement>(null);
  const { load } = access;
  useEffect(() => { if (!host) heading.current?.focus(); }, [host]);
  useEffect(() => {
    let current = true;
    void load(filter, offset).then((page) => {
      if (!current) return;
      if (offset > 0 && !page.items.length) {
        setOffset(Math.max(0, Math.floor((page.total - 1) / pageSize) * pageSize));
        return;
      }
      setResult({ offset, expected, page });
    }, () => { if (current) setResult({ offset, expected }); });
    return () => { current = false; };
  }, [filter, offset, load, expected, retry]);
  const response = result?.offset === offset && result.expected === expected ? result : undefined;
  const page = response?.page;
  const entries = (page?.items ?? []).flatMap((item) => (item.targets.length ? item.targets : [item]).map((target) =>
    ({ item, target, key: { chunkId: item.id, cueId: target.cueId } })));
  const selected = selection && (entries.find(({ key }) => key.chunkId === selection.key.chunkId &&
    key.cueId === selection.key.cueId) ?? (selection.next ? entries[selection.at] ?? entries[entries.length - 1] : undefined));
  function changePage(next: number) {
    access.stopListening?.();
    setSelection(undefined);
    setOffset(next);
  }

  const selectedAt = entries.indexOf(selected!);
  function openAt(index: number) {
    const entry = entries[index];
    if (!entry) {
      const nextOffset = index < 0 ? Math.max(0, offset - pageSize) : page?.nextOffset;
      if (nextOffset == null || nextOffset === offset) return;
      setSelection({ key: { chunkId: -1 }, at: index < 0 ? Number.MAX_SAFE_INTEGER : 0, next: true });
      setOffset(nextOffset);
      return;
    }
    activate?.();
    access.stopListening?.();
    setMessage("");
    setSelection({ key: entry.key, at: index });
  }
  useEffect(() => {
    if (!host || !selected || !active) return;
    access.locate(filter, selected.target);
  // Only relocate on navigation, not transport refreshes or audition.
  }, [host, active, result?.offset, selected?.key.chunkId, selected?.key.cueId]);
  function closeReview() {
    access.stopListening?.();
    setSelection(undefined);
  }
  const review = selected && access.detail && access.resolve && <SpeechReviewForm
    key={JSON.stringify(selected.key)} reviewKey={selected.key} access={access} filter={filter}
    previous={host && (selectedAt > 0 || offset > 0) ? () => openAt(selectedAt - 1) : undefined}
    next={host && (selectedAt < entries.length - 1 || page?.nextOffset != null) ? () => openAt(selectedAt + 1) : undefined}
    close={host ? closeReview : undefined}
    saved={() => {
      closeReview();
      setMessage("已核对");
      setResult(undefined);
      setRetry((value) => value + 1);
    }} />;
  const legacyAudition = !selection && access.audition && (access.audition.url
    ? <audio controls autoPlay src={access.audition.url} aria-label="核对片段原音" />
    : <p role={access.audition.error ? "alert" : "status"}>{access.audition.error ?? "正在准备片段原音…"}</p>);
  return <section className="speech-issues" aria-label={label}>
    <h3 ref={heading} tabIndex={-1}>{label}</h3>
    {!host && <p>时间以原素材为准。</p>}
    {message && <p role="status">{message}</p>}
    {host ? active && review && <SpeechReviewPopover fromSidebar key={JSON.stringify(selected?.key)} host={host}
      anchor={() => selected ? access.anchor?.(filter, selected.target) ?? null : null} close={closeReview}>
      {review}
    </SpeechReviewPopover> : <>{review}{legacyAudition}</>}
    {!response && <p role="status">正在读取片段…</p>}
    {response && !page && <p role="alert">片段未能加载。 <button type="button" onClick={() => {
      setResult(undefined);
      setRetry((value) => value + 1);
    }}>重新读取</button></p>}
    {page && !page.total && <p role="status">目前没有这类片段。</p>}
    {page && !!page.items.length && <>
      <ol className="speech-issue-list" start={offset + 1}>
        {host ? entries.map(({ item, target, key }, index) => {
          const available = access.canLocate(filter, target);
          const reason = [...new Set([item.reason, target.reason].filter(Boolean))].join("\n");
          return <li key={JSON.stringify(key)}>
            <SpeechIssueCard filter={filter} target={target} reason={reason} available={available}
              selected={Boolean(active && selected?.key.chunkId === item.id && selected.key.cueId === target.cueId)}
              onOpen={() => openAt(index)} />
          </li>;
        }) : page.items.map((item) => <li key={item.id}>
          <div className="speech-issue-time">{timestamp(item.startUs)} – {timestamp(item.endUs)}</div>
          {item.reason && <p>{item.reason}</p>}
          {(item.targets.length ? item.targets : [item]).map((target) => {
            const available = access.canLocate(filter, target);
            return <div className="speech-issue-target" key={target.cueId ?? target.startUs}>
              {target.text && <strong>{target.text}</strong>}
              {target !== item && target.reason && <p>{target.reason}</p>}
              {!item.reason && !target.reason && <p>此片段未记录具体原因。</p>}
              <div className="speech-issue-actions">
                  {access.detail && access.resolve && <button type="button" onClick={() => openAt(entries.findIndex((entry) => entry.item === item && entry.target === target))}>核对</button>}
                  {available && <button type="button" onClick={() => { if (access.locate(filter, target)) close?.(); }}>定位</button>}
                  <button type="button" onClick={() => access.listen(filter, target)}>试听原音</button>
              </div>
            </div>;
          })}
        </li>)}
      </ol>
      {(offset > 0 || page.nextOffset != null) && <nav aria-label="核对片段分页">
        <button type="button" disabled={!offset} onClick={() => changePage(Math.max(0, offset - pageSize))}>上一页</button>
        <span>{offset + 1}–{offset + page.items.length} / {page.total}</span>
        <button type="button" disabled={page.nextOffset == null} onClick={() => changePage(page.nextOffset ?? offset)}>下一页</button>
      </nav>}
    </>}

  </section>;
}
