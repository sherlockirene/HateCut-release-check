import { useLayoutEffect, useRef, useState, type PointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import "./SpeechReviewForm.css";
import { placeReview } from "./reviewPlacement";

type Props = {
  host: HTMLElement;
  label?: string;
  related?: string;
  anchorLine?: number;
  fromSidebar?: boolean;
  anchor?: () => HTMLElement | null;
  close(): void;
  children: ReactNode;
};

export function SpeechReviewPopover({ host, anchor, close, children, fromSidebar, label = "正文核对", related, anchorLine }: Props) {
  const panel = useRef<HTMLElement>(null);
  const [point, setPoint] = useState<{ x: number; y: number }>();
  const moved = useRef<typeof point>(undefined);
  const drag = useRef<{ pointer: number; dx: number; dy: number }>(undefined);
  const previousFocus = useRef<HTMLElement>(null);
  const callbacks = useRef({ anchor, close, anchorLine });
  callbacks.current = { anchor, close, anchorLine };

  useLayoutEffect(() => {
    const element = panel.current;
    if (!element) return;
    const focused = document.activeElement;
    if (focused instanceof HTMLElement && focused !== document.body && !element.contains(focused)) previousFocus.current = focused;
    element.focus({ preventScroll: true });

    function update() {
      if (!element) return;
      const bounds = host.getBoundingClientRect();
      const rects = Array.from(callbacks.current.anchor?.()?.getClientRects() ?? []);
      const wanted = rects[callbacks.current.anchorLine ?? -1];
      const visible = (item: DOMRect) => item.bottom > bounds.top && item.top < bounds.bottom;
      const rect = wanted && visible(wanted) ? wanted : rects.find(visible);
      const position = placeReview(bounds, element.getBoundingClientRect(), rect, moved.current);
      setPoint((current) => current?.x === position.x && current.y === position.y ? current : position);
    }

    function outside(event: globalThis.PointerEvent) {
      // Let the card click switch reviews before collapsing the previous card shifts the list.
      if (related && event.target instanceof Element && event.target.closest(related)) return;
      if (fromSidebar &&
          event.target instanceof Element && event.target.closest(".speech-issue-entry")) return;
      if (event.target instanceof Node && !element?.contains(event.target)) callbacks.current.close();
    }

    function escape(event: KeyboardEvent) {
      if (event.key !== "Escape" || event.isComposing) return;
      event.preventDefault();
      event.stopPropagation();
      callbacks.current.close();
      const target = previousFocus.current?.isConnected ? previousFocus.current : callbacks.current.anchor?.();
      target?.focus({ preventScroll: true });
    }

    const observer = new ResizeObserver(update);
    observer.observe(element);
    observer.observe(host);
    const frame = requestAnimationFrame(update);
    document.addEventListener("scroll", update, true);
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("keydown", escape, true);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      document.removeEventListener("scroll", update, true);
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("keydown", escape, true);
    };
  }, [host, anchorLine]);

  function startDrag(event: PointerEvent<HTMLElement>) {
    if (event.button !== 0 || !(event.target instanceof Element)
      || !event.target.closest(".speech-review-heading") || event.target.closest("button") || !point) return;
    event.preventDefault();
    drag.current = { pointer: event.pointerId, dx: event.clientX - point.x, dy: event.clientY - point.y };
    event.currentTarget.setPointerCapture(event.pointerId);
  }

  function moveDrag(event: PointerEvent<HTMLElement>) {
    const current = drag.current;
    if (current?.pointer !== event.pointerId) return;
    const position = placeReview(host.getBoundingClientRect(), event.currentTarget.getBoundingClientRect(), undefined,
      { x: event.clientX - current.dx, y: event.clientY - current.dy });
    moved.current = position;
    setPoint(position);
  }

  return createPortal(<section ref={panel} className="speech-review-popover" role="dialog" aria-label={label}
    tabIndex={-1} style={{ left: point?.x, top: point?.y, opacity: point ? undefined : 0 }}
    onPointerDown={startDrag} onPointerMove={moveDrag} onLostPointerCapture={() => { drag.current = undefined; }}>
    {children}
  </section>, host);
}
