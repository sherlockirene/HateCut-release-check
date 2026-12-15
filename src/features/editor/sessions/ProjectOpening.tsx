import { ArrowLeft, AudioLines, CircleAlert } from "lucide-react";
import "./ProjectOpening.css";

export default function ProjectOpening({ title, stage, error, onHome }: {
  title: string;
  stage: string;
  error?: string;
  onHome(): void;
}) {
  return <main className="project-opening">
    <header>
      <button type="button" onClick={onHome}><ArrowLeft size={16} aria-hidden />返回首页</button>
    </header>
    <div className="project-opening-content">
      <div className="project-opening-icon">
        {error ? <CircleAlert size={25} aria-hidden /> : <AudioLines size={25} aria-hidden />}
      </div>
      <h1>{title}</h1>
      {error ? <div role="alert">
        <p>暂时无法读取项目，正在重试。</p>
        <p className="project-opening-detail">{error}</p>
      </div> : <div role="status">
        <p>正在打开项目</p>
        <p className="project-opening-detail">{stage}</p>
      </div>}
      {!error && <progress aria-label="打开项目" />}
    </div>
  </main>;
}
