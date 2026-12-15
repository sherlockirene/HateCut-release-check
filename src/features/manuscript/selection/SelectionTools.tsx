import { useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";

type Rect = { left: number; right: number; top: number; bottom: number };
type Size = { width: number; height: number };

export function placeSelectionTools(anchor: Rect, size: Size, viewport: Size, topInset = 0) {
  const gap = 8;
  const edge = 10;
  const width = Math.min(size.width, viewport.width - edge * 2);
  const left = Math.max(edge, Math.min((anchor.left + anchor.right - width) / 2, viewport.width - width - edge));
  const above = anchor.top - size.height - gap;
  const below = Math.min(anchor.bottom + gap, viewport.height - size.height - edge);
  return { left, top: above >= topInset + edge ? above : Math.max(topInset + edge, below) };
}

type Props = {
  root: RefObject<HTMLDivElement | null>;
  ids: string[];
  anchorOffset?: number;
  children: ReactNode;
  onDismiss?: () => void;
};

export default function SelectionTools({ root, ids, anchorOffset, children, onDismiss }: Props) {
  const element = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<{ left: number; top: number } | null>(null);
  const key = ids.join(" ");
  const dismiss = useRef(onDismiss);
  dismiss.current = onDismiss;

  useLayoutEffect(() => {
    const surface = root.current;
    const panel = element.current;
    if (!surface || !panel || !key) return;
    const selected = new Set(key.split(" "));
    function close() {
      window.getSelection()?.removeAllRanges();
      dismiss.current?.();
    }
    function onPointerDown(event: PointerEvent) {
      if (!(event.target instanceof Element) || panel?.contains(event.target)) return;
      if (surface?.contains(event.target) && event.target.closest("[data-piece], [data-drag-piece]")) return;
      close();
    }
    function onKeyDown(event: KeyboardEvent) {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      close();
    }
    let frame = 0;
    function update() {
      if (!surface || !panel) return;
      const rects = [...surface.querySelectorAll<HTMLElement>("[data-selected-id]")]
        .filter((node) => selected.has(node.dataset.selectedId ?? ""))
        .flatMap((node) => Array.from(node.getClientRects()));
      const headerBottom = document.querySelector(".titlebar")?.getBoundingClientRect().bottom ?? 0;
      const anchor = rects.find((rect) => rect.top >= headerBottom + 4 && rect.bottom <= window.innerHeight - 46);
      if (!anchor) {
        setPosition(null);
        return;
      }
      const next = placeSelectionTools(anchor, { width: panel.offsetWidth, height: panel.offsetHeight },
        { width: window.innerWidth, height: window.innerHeight }, headerBottom);
      setPosition((previous) => previous?.left === next.left && previous.top === next.top ? previous : next);
    }

    function schedule() {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(update);
    }

    const observer = new ResizeObserver(schedule);
    observer.observe(panel);
    observer.observe(surface);
    window.addEventListener("resize", schedule);
    window.addEventListener("scroll", schedule, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("keydown", onKeyDown, true);
    schedule();
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("keydown", onKeyDown, true);
      observer.disconnect();
    };
  }, [root, key, anchorOffset]);

  return <div ref={element} className="selection-dock" style={position && key ? position : { visibility: "hidden" }}>
    {children}
  </div>;
}
