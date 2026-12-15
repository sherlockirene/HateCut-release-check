type Props = {
  files: readonly string[];
  error: string;
  busy: boolean;
  onCancel(): void;
  onOpenWithoutMedia(): void;
  onChooseFolder(): void;
};

export default function ProjectRelinkView({ files, error, busy, onCancel, onOpenWithoutMedia, onChooseFolder }: Props) {
  return <div className="import-overlay" role="dialog" aria-modal="true" aria-label="重新链接素材">
    <section className="import-workspace">
      <header className="project-panel-heading"><h1>重新链接素材</h1></header>
      <p>在其他目录中查找以下录音。</p>
      <ul>{files.map((file) => <li key={file}>{file}</li>)}</ul>
      {error && <p className="import-error" role="alert">{error}</p>}
      <footer className="import-footer">
        <button className="material-secondary" disabled={busy} onClick={onCancel}>取消</button>
        <button className="material-secondary" disabled={busy} onClick={onOpenWithoutMedia}>暂时打开</button>
        <button className="import-primary" disabled={busy} onClick={onChooseFolder}>选择素材目录…</button>
      </footer>
    </section>
  </div>;
}
