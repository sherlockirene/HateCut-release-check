import { leaveProjectAudio, openProjectAudio, projectAudioBusy } from "../../../platform/nativeProjectAudio";
import { AudioLines } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import ConfirmationDialog from "../../../shared/confirmation/ConfirmationDialog";
import { projectError } from "../../projects/projectError";

export function useProjectAudio(path: string) {
  const [key, setKey] = useState<number>();
  const [failure, setFailure] = useState("");
  const opening = useRef<Promise<number | undefined>>(undefined);
  const left = useRef<number>(undefined);
  useEffect(() => {
    let mounted = true;
    setFailure("");
    setKey(undefined);
    // Strict Mode tears down its probe synchronously. Do not admit two
    // competing generations on the blocking pool.
    const begin = Promise.resolve().then(() => mounted
      ? openProjectAudio(path)
      : undefined)
      .then(serial => {
        if (!mounted && serial === undefined) return;
        if (!Number.isSafeInteger(serial)) throw new Error("音频会话不可用。");
        if (mounted) setKey(serial);
        return serial;
      }).catch(error => {
        if (mounted) setFailure(projectError(error));
        return undefined;
      });
    opening.current = begin;
    return () => {
      mounted = false;
      // Abnormal unmount (e.g. hot reload). Stale generations cannot detach
      // a subsequently opened editor; normal exits already made the choice.
      void begin.then(session => {
        if (session && session !== left.current) return leaveProjectAudio(path, session, false);
      }).catch(() => {});
    };
  }, [path]);
  return { key, failure, opening, left };
}

export function useProjectExit(path: string, audio: ReturnType<typeof useProjectAudio>,
  prepared: () => Promise<void> | undefined, onHome: () => void) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const request = useRef<{ stop: () => void; button: HTMLElement | null }>(undefined);
  const pending = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, [path]);

  async function leave(pause?: boolean) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError("");
    try {
      const session = await audio.opening.current;
      if (session !== undefined) {
        await prepared();
        if (!mounted.current) return;
        if (pause === undefined && await projectAudioBusy(path, session)) {
          setOpen(true);
          return;
        }
        if (!mounted.current) return;
        await leaveProjectAudio(path, session, pause === true);
        audio.left.current = session;
      }
      if (!mounted.current) return;
      request.current?.stop();
      onHome();
    } catch (e) {
      if (!mounted.current) return;
      setError(projectError(e));
      setOpen(true);
    } finally {
      pending.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  return {
    requestHome(stop: () => void) {
      if (pending.current || open) return;
      request.current = { stop, button: document.activeElement as HTMLElement | null };
      void leave();
    },
    dialog: <ConfirmationDialog open={open} onOpenChange={value => { if (!pending.current) setOpen(value); }}
      restoreFocus={() => request.current?.button?.focus({ preventScroll: true })}
      icon={<AudioLines size={22} />} title="返回首页后继续处理音频？"
      description="继续处理会在后台运行。暂停会保留已有结果，当前片段完成后停止。重新打开项目后，可在任务概览中继续语音处理。"
      busy={busy} error={error}
      alternative={{ label: "暂停处理并返回", onClick: () => void leave(true) }}
      confirmLabel="继续处理并返回" onConfirm={() => void leave(false)} />,
  };
}
