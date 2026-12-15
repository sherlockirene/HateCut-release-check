import * as Alert from "@radix-ui/react-alert-dialog";
import { version as appVersion } from "../../../package.json";
import { checkAppUpdate, downloadAppUpdate, installAppUpdate, type AppUpdateInfo as Info } from "../../platform/nativeUpdates";
import { ArrowDown, Check, RefreshCw, ShieldCheck, WifiOff } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { productName } from "../../shared/product";
import "../../shared/confirmation/ConfirmationDialog.css";
import "./UpdateDialog.css";

type Stage = "disabled" | "checking" | "current" | "available" | "downloading" | "ready" | "installing" | "failed";
const titles = {
  disabled: "未配置更新渠道", checking: "正在检查更新", current: "已是最新版本", available: "发现新版本",
  downloading: "正在下载更新", ready: "更新已就绪", installing: "正在安装更新", failed: "更新未完成",
};
const locked = (stage: Stage) => stage === "installing";

export function UpdateContent({ stage, info, progress, error, onAction }: {
  stage: Stage; info?: Info; progress: number; error?: string; onAction: () => void;
}) {
  const Icon = stage === "failed" ? WifiOff : stage === "ready" ? ShieldCheck : stage === "current" ? Check
    : stage === "checking" || stage === "installing" ? RefreshCw : ArrowDown;
  const description = stage === "disabled" ? "此版本不会自动检查更新。"
    : stage === "ready" ? "签名验证通过。安装后将重新启动应用。"
    : stage === "installing" ? "请保持应用打开，安装完成后会自动重启。"
    : stage === "failed" ? error || "请检查网络连接后重试。"
    : info?.available ? ["新版本 " + info.version, info.bytes && (info.bytes / 1048576).toFixed(1) + " MB"].filter(Boolean).join("  ·  ")
    : stage === "current" ? "无需更新" : "正在获取版本信息…";
  return <>
    <div className="update-heading">
      <span className="update-symbol" aria-hidden="true"><Icon size={26} strokeWidth={2.2} /></span>
      <div aria-live="polite">
        <Alert.Title className="confirmation-dialog-title">{titles[stage]}</Alert.Title>
        <Alert.Description className="confirmation-dialog-description">{productName} · 当前版本 {info?.current ?? appVersion}<br />{description}</Alert.Description>
      </div>
    </div>
    {stage === "available" && info && info.changes.length > 0 &&
      <ul className="update-notes">{info.changes.map((line, i) => <li key={i}>{line}</li>)}</ul>}
    {stage === "downloading" && <div className="update-meter">
      <progress max="100" value={progress} aria-label="更新下载进度" /><span>{progress}%</span>
    </div>}
    {stage === "ready" && <p className="update-hint">版本 {info?.version} · 此版本未经 Apple 公证，重启后可能需要在「隐私与安全性」中允许打开。</p>}
    <div className="confirmation-dialog-actions">
      <Alert.Cancel className="confirmation-dialog-cancel" disabled={locked(stage)}>
        {stage === "current" || stage === "disabled" ? "完成" : stage === "checking" ? "取消" : stage === "downloading" ? "后台下载" : locked(stage) ? "请稍候…" : "稍后"}
      </Alert.Cancel>
      {stage === "available" && <button className="confirmation-dialog-confirm" onClick={onAction}>下载更新</button>}
      {stage === "ready" && <button className="confirmation-dialog-confirm" onClick={onAction}>安装并重新启动</button>}
      {stage === "failed" && <button className="confirmation-dialog-confirm" onClick={onAction}>重试</button>}
    </div>
  </>;
}

let prompted = false;
// The home page unmounts while editing. Keep the verified download in this app session.
let transfer: { info: Info; done: Promise<void>; progress: number; notify?: (n: number) => void } | undefined;

export default function UpdateDialog({ disabled }: { disabled: boolean }) {
  const [open, setOpen] = useState(false);
  const [stage, setStage] = useState<Stage>(transfer ? "downloading" : "checking");
  const [info, setInfo] = useState<Info | undefined>(transfer?.info);
  const [error, setError] = useState("");
  const [progress, setProgress] = useState(0);
  const request = useRef(0);
  const trigger = useRef<HTMLButtonElement>(null);

  function fail(reason: unknown) {
    setStage("failed");
    setError(typeof reason === "object" && reason && "message" in reason ? String(reason.message) : "请稍后重试。");
  }

  async function check(silent: boolean) {
    const id = ++request.current;
    setInfo(undefined);
    setStage("checking");
    if (!silent) setOpen(true);
    try {
      const result = await checkAppUpdate();
      if (id !== request.current) return;
      setInfo(result);
      setStage(result.channel === "disabled" ? "disabled" : result.available ? "available" : "current");
      if (silent && !result.available) prompted = true;
      if (silent && result.available && !document.querySelector('[role="alertdialog"],dialog[open]')) {
        prompted = true;
        setOpen(true);
      }
    } catch (reason) {
      if (id !== request.current) return;
      if (silent) prompted = true;
      else fail(reason);
    }
  }

  useEffect(() => {
    if (disabled || prompted) return;
    const timer = window.setTimeout(() => { if (!prompted) void check(true); }, 1800);
    return () => { window.clearTimeout(timer); request.current++; };
  }, [disabled]);

  useEffect(() => {
    const current = transfer;
    if (!current || stage !== "downloading") return;
    let active = true;
    setProgress(current.progress);
    current.notify = setProgress;
    current.done.then(() => { if (active) setStage("ready"); }, reason => {
      if (active) { transfer = undefined; fail(reason); }
    });
    return () => { active = false; current.notify = undefined; };
  }, [stage]);

  async function action() {
    if (!info || stage === "failed") return check(false);
    const version = info.version;
    try {
      if (stage === "ready") {
        transfer = undefined;
        setStage("installing");
        await installAppUpdate(version);
        return;
      }
      setProgress(0);
      setStage("downloading");
      const { done, onProgress } = downloadAppUpdate(version);
      const current = transfer = { info, done, progress: 0, notify: setProgress };
      onProgress(n => { current.progress = n; current.notify?.(n); });
      void done.catch(() => {});
    } catch (reason) { fail(reason); }
  }

  return <>
    <button type="button" ref={trigger} disabled={disabled} aria-label={stage === "ready" ? "安装更新" : stage === "downloading" ? "查看下载进度" : "检查更新"} title="软件更新"
      onClick={() => {
        prompted = true;
        if (stage === "ready" || stage === "downloading") setOpen(true);
        else void check(false);
      }}>{stage === "ready" ? <ShieldCheck size={15} aria-hidden /> : <RefreshCw size={15} aria-hidden />}
      {stage === "downloading" ? progress + "%" : stage === "ready" ? "安装更新" : null}</button>
    <Alert.Root open={open} onOpenChange={next => {
      if (!locked(stage)) { request.current++; setOpen(next); }
    }}>
      <Alert.Portal>
        <Alert.Overlay className="confirmation-dialog-scrim" />
        <Alert.Content className="confirmation-dialog update-dialog" data-update-stage={stage}
          onCloseAutoFocus={event => { event.preventDefault(); trigger.current?.focus(); }}>
          <UpdateContent {...{ stage, info, progress, error }} onAction={() => void action()} />
        </Alert.Content>
      </Alert.Portal>
    </Alert.Root>
  </>;
}
