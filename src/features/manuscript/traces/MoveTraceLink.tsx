import { useLayoutEffect, useState, type RefObject } from "react";
import { ArrowDown, ArrowUp } from "lucide-react";
import "./MoveTraceLink.css";

export type MoveEnd = "origin" | "destination";
export type SelectedMove = { id: string; end: MoveEnd; canRestore: boolean };
const edgeInset = 20;

export const otherMoveEnd = (end: MoveEnd) => end === "origin" ? "destination" : "origin";

export function findMoveEnd(article: HTMLElement | null, id: string, end: MoveEnd) {
  return article?.querySelector<HTMLElement>(`[data-move-id="${CSS.escape(id)}"][data-move-end="${end}"]`);
}

export function connectorLayout(origin: number, destination: number, viewport: { top: number; bottom: number }) {
  const { top, bottom } = viewport;
  if (bottom - top < edgeInset * 2) return null;
  const offscreen = (position: number) => position < top ? "up" as const : position > bottom ? "down" as const : null;
  const originOutside = offscreen(origin);
  const destinationOutside = offscreen(destination);
  if (originOutside && destinationOutside) return null;
  const clamp = (position: number, direction: "up" | "down" | null) => direction === "up" ? top + edgeInset
    : direction === "down" ? bottom - edgeInset : position;
  return {
    origin: clamp(origin, originOutside),
    destination: clamp(destination, destinationOutside),
    offscreen: originOutside ? { end: "origin" as const, direction: originOutside }
      : destinationOutside ? { end: "destination" as const, direction: destinationOutside } : null,
  };
}

type Props = {
  article: RefObject<HTMLElement | null>;
  active: SelectedMove;
  documentVersion: unknown;
  onJump(end: MoveEnd): void;
};

export default function MoveTraceLink({ article, active, documentVersion, onJump }: Props) {
  const [layout, setLayout] = useState<ReturnType<typeof connectorLayout>>(null);
  useLayoutEffect(() => {
    const host = article.current;
    const viewport = host?.closest(".editor-manuscript");
    if (!host || !viewport) return;
    let frame = 0;
    let pressed: HTMLElement[] = [];
    function measure() {
      if (!host || !viewport) return;
      const origin = findMoveEnd(host, active.id, "origin");
      const destination = findMoveEnd(host, active.id, "destination");
      for (const node of pressed) if (node !== origin && node !== destination) node.setAttribute("aria-pressed", "false");
      pressed = [origin, destination].filter((node): node is HTMLElement => Boolean(node));
      for (const node of pressed) node.setAttribute("aria-pressed", "true");
      if (!origin || !destination) { setLayout(null); return; }
      const middle = (node: HTMLElement) => {
        const rect = node.getBoundingClientRect();
        return (rect.top + rect.bottom) / 2;
      };
      const hostTop = host.getBoundingClientRect().top;
      const pane = viewport.getBoundingClientRect();
      setLayout(connectorLayout(middle(origin) - hostTop, middle(destination) - hostTop,
        { top: Math.max(pane.top, 0) - hostTop, bottom: Math.min(pane.bottom, window.innerHeight) - hostTop }));
    }
    function schedule() {
      window.cancelAnimationFrame(frame);
      frame = window.requestAnimationFrame(measure);
    }
    const resize = new ResizeObserver(schedule);
    resize.observe(host);
    resize.observe(viewport);
    viewport.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
    schedule();
    return () => {
      resize.disconnect();
      viewport.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      window.cancelAnimationFrame(frame);
      for (const node of pressed) node.setAttribute("aria-pressed", "false");
    };
  }, [article, active.id, documentVersion]);

  if (!layout) return null;
  const { origin, destination, offscreen } = layout;
  const direction = offscreen?.direction === "up" ? ArrowUp : ArrowDown;
  const title = (end: MoveEnd) => end === "origin" ? "跳到原位" : "跳到新位置";
  const Direction = direction;
  return <div className="move-connector" data-move-link={active.id}>
    <span className="move-connector-line" aria-hidden="true"
      style={{ top: Math.min(origin, destination), height: Math.max(2, Math.abs(origin - destination)) }} />
    {offscreen?.end !== "origin" && <span className="move-connector-origin" aria-hidden="true" style={{ top: origin }} />}
    {offscreen?.end !== "destination" && <span className="move-connector-destination" aria-hidden="true" style={{ top: destination }} />}
    {offscreen && <button type="button" className="move-connector-edge" style={{ top: layout[offscreen.end] }}
      onClick={() => onJump(offscreen.end)}><Direction size={13} aria-hidden="true" />{title(offscreen.end)}</button>}
  </div>;
}
