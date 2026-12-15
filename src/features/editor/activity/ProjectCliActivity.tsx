import { useEffect, useRef, useState, type ReactNode } from "react";
import { readCliActivity, type CliActivity } from "../../../platform/cliActivity";
import { CliActivityIndicator } from "./CliActivityIndicator";
import { activityPollDelay, advanceActivity, dismissActivity, idleActivity, initialActivity } from "./cliActivity";


type Props = { path: string; children: ReactNode; read?: () => CliActivity[] };

export function ProjectCliActivity({ path, children, read }: Props) {
  return <ActivityForProject key={path} path={path} read={read}>{children}</ActivityForProject>;
}

function ActivityForProject({ path, children, read }: Props) {
  const state = useRef<ReturnType<typeof initialActivity> | null>(null);
  const [view, setView] = useState(idleActivity);

  useEffect(() => {
    let canceled = false;
    let timer: number;
    let lastContact = Date.now();
    state.current = initialActivity(lastContact);
    function apply(calls: CliActivity[], now: number) {
      if (canceled || !state.current) return;
      const previous = state.current;
      state.current = advanceActivity(previous, calls, now);
      if (state.current.view !== previous.view) setView(state.current.view);
    }
    async function refresh() {
      try {
        const calls = read ? read() : await readCliActivity(path);
        lastContact = Date.now();
        apply(calls, lastContact);
      } catch {
        const now = Date.now();
        if (state.current && now - lastContact >= 1000) {
          const interrupted = Array.from(state.current.observed.values(), (call) =>
            call.status === "running" ? { ...call, status: "stopped" as const } : call);
          apply(interrupted, now);
        }
      } finally {
        if (!canceled && state.current) timer = window.setTimeout(refresh, activityPollDelay(state.current, !!read));
      }
    }
    void refresh();
    return () => { canceled = true; window.clearTimeout(timer); };
  }, [path, read]);

  return <div className="cli-activity-workspace cli-activity-surface">
    {children}
    <CliActivityIndicator view={view} dismiss={() => {
      if (!state.current) return;
      state.current = dismissActivity(state.current);
      setView(state.current.view);
    }} />
  </div>;
}
