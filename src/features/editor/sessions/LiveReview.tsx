import type { LiveSnapshot } from "./liveSync";

type Props = {
  path: string;
  snapshot: Pick<LiveSnapshot, "revision" | "intents">;
  describe: (id: string) => string;
  busy: boolean;
  error: string;
  onApprove: (id: number) => void;
  onReveal: (ids: string[]) => void;
};

export default function LiveReview({ path, snapshot, describe, busy, error, onApprove, onReveal }: Props) {
  const label = { pending: "待确认", approved: "已确认，等待 CLI 应用", applied: "已应用" };
  return (
    <section className="live-review" aria-label="剪辑意向">
      <div className="live-heading"><h2>剪辑意向</h2><span>序列版本 {snapshot.revision}</span></div>
      <label className="live-path">协作项目路径
        <input aria-label="协作项目路径" value={path} readOnly onFocus={(event) => event.currentTarget.select()} />
      </label>
      {error && <p role="alert" className="live-error">{error}</p>}
      {snapshot.intents.length === 0 && <p className="live-empty">Codex 提交的剪辑意向会显示在这里。</p>}
      {[...snapshot.intents].reverse().map((intent) => {
        const stale = intent.status !== "applied" && intent.baseRevision !== snapshot.revision;
        return (
          <article key={intent.id} className="live-intent">
            <header><h3>{intent.title}</h3><span>{stale ? "版本已更新，请重新提交" : label[intent.status]}</span></header>
            <ul>
              {intent.operations.map((operation, index) => (
                <li key={index}>
                  {"ids" in operation ? <button onClick={() => onReveal(operation.ids)}>
                    <strong>{operation.op === "delete" ? "删除" : "移动"}</strong> {operation.ids.map(describe).join(" ")}
                  </button> : <span>{operation.assetId} · {operation.op === "wave_delete" ? "波纹删除" : `静音轨 ${operation.stream}`} · {(operation.startUs / 1e6).toFixed(3)}–{(operation.endUs / 1e6).toFixed(3)} 秒
                    {operation.op === "wave_mute" && operation.keepStreams.length > 0 && ` · 保留轨 ${operation.keepStreams.join("、")}`}</span>}
                  {operation.op === "move" && <small>{operation.before ? `移到「${describe(operation.before)}」前` : "移到文稿末尾"}</small>}
                </li>
              ))}
            </ul>
            {intent.status === "pending" && !stale && <button className="live-approve" disabled={busy} onClick={() => onApprove(intent.id)}>确认意向</button>}
          </article>
        );
      })}
    </section>
  );
}
