import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type PointerEvent } from "react";
import { dragSelection, timeAtPointer, wheelZoom, zoomAround } from "./timelineGestures";
import type { Span } from "./timeline";

type Drag = { kind: "seek" | "range"; id: number; x: number; time: number };

export function useTimelineGestures(
  duration: number,
  cursor: number,
  expanded: boolean,
  onSeek: (time: number) => void,
  onRange?: (range?: Span) => void,
) {
  const viewport = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  const [seekPreview, setSeekPreview] = useState<number>();
  const [rangePreview, setRangePreview] = useState<Span>();
  const [zoom, setZoom] = useState(1);
  const pendingZoom = useRef<{ scale: number; scroll: number } | undefined>(undefined);
  const [visibleWindow, setWindow] = useState({ width: 0, scroll: 0, scrollbar: 0 });

  useLayoutEffect(() => {
    const view = viewport.current;
    if (!view) return;
    if (pendingZoom.current?.scale === zoom) {
      view.scrollLeft = pendingZoom.current.scroll;
      pendingZoom.current = undefined;
    }
    const readWindow = () => {
      const next = { width: view.clientWidth, scroll: view.scrollLeft, scrollbar: view.offsetHeight - view.clientHeight };
      setWindow((last) => last.width === next.width && last.scroll === next.scroll && last.scrollbar === next.scrollbar ? last : next);
    };
    readWindow();
    const observer = new ResizeObserver(readWindow);
    observer.observe(view);
    view.addEventListener("scroll", readWindow, { passive: true });
    return () => {
      observer.disconnect();
      view.removeEventListener("scroll", readWindow);
    };
  }, [zoom]);

  const position = duration > 0 ? Math.max(0, Math.min(1, (seekPreview ?? cursor) / duration)) : 0;
  useEffect(() => {
    const view = viewport.current;
    if (!view || drag.current || !duration) return;
    const x = view.scrollWidth * cursor / duration;
    if (x < view.scrollLeft || x > view.scrollLeft + view.clientWidth - 12) {
      view.scrollLeft = x - view.clientWidth / 2;
    }
  }, [cursor, duration]);

  function changeZoom(factor: number, clientX?: number) {
    const view = viewport.current;
    if (!view?.clientWidth || !duration || !expanded || drag.current) return;
    const width = view.clientWidth;
    const scale = pendingZoom.current?.scale ?? zoom;
    const scroll = pendingZoom.current?.scroll ?? view.scrollLeft;
    const playheadX = position * width * scale - scroll;
    const anchor = clientX === undefined
      ? (playheadX >= 0 && playheadX <= width ? playheadX : width / 2)
      : Math.max(0, Math.min(width, clientX - view.getBoundingClientRect().left));
    const next = clientX === undefined
      ? zoomAround(scale, factor, width, position * width * scale - anchor, anchor)
      : zoomAround(scale, factor, width, scroll, anchor);
    if (next.scale === scale) return;
    pendingZoom.current = next.scale === zoom ? undefined : next;
    if (next.scale === zoom) view.scrollLeft = next.scroll;
    setZoom(next.scale);
  }

  const zoomFromGesture = useEffectEvent(changeZoom);
  useEffect(() => {
    const view = viewport.current;
    if (!view || !expanded) return;
    let gestureScale: number | undefined;
    type PinchEvent = Event & { scale: number; clientX: number };
    function wheel(event: WheelEvent) {
      if (!event.ctrlKey) return;
      event.preventDefault();
      if (gestureScale === undefined) zoomFromGesture(wheelZoom(event.deltaY, event.deltaMode), event.clientX);
    }
    function startPinch(event: Event) {
      event.preventDefault();
      gestureScale = (event as PinchEvent).scale || 1;
    }
    function pinch(event: Event) {
      event.preventDefault();
      const { scale, clientX } = event as PinchEvent;
      if (scale > 0 && gestureScale) {
        zoomFromGesture(scale / gestureScale, Number.isFinite(clientX) ? clientX : undefined);
        gestureScale = scale;
      }
    }
    function endPinch(event: Event) {
      event.preventDefault();
      gestureScale = undefined;
    }
    view.addEventListener("wheel", wheel, { passive: false });
    view.addEventListener("gesturestart", startPinch, { passive: false });
    view.addEventListener("gesturechange", pinch, { passive: false });
    view.addEventListener("gestureend", endPinch, { passive: false });
    return () => {
      view.removeEventListener("wheel", wheel);
      view.removeEventListener("gesturestart", startPinch);
      view.removeEventListener("gesturechange", pinch);
      view.removeEventListener("gestureend", endPinch);
    };
  }, [expanded]);

  function pointerTime(event: PointerEvent<HTMLInputElement>) {
    const rect = canvas.current?.getBoundingClientRect();
    return rect ? timeAtPointer(event.clientX, rect, duration) : 0;
  }

  function start(event: PointerEvent<HTMLInputElement>, kind: Drag["kind"]) {
    if (event.button !== 0 || !event.isPrimary || drag.current) return;
    const time = pointerTime(event);
    drag.current = { kind, id: event.pointerId, x: event.clientX, time };
    event.currentTarget.setPointerCapture(event.pointerId);
    event.currentTarget.focus({ preventScroll: true });
    event.preventDefault();
    if (kind === "seek") setSeekPreview(time);
  }

  function move(event: PointerEvent<HTMLInputElement>) {
    const origin = drag.current;
    if (!origin || origin.id !== event.pointerId) return;
    const time = pointerTime(event);
    if (origin.kind === "seek") setSeekPreview(time);
    else setRangePreview(dragSelection(origin.x, event.clientX, origin.time, time));
  }

  function cancel() {
    if (!drag.current) return false;
    drag.current = null;
    setSeekPreview(undefined);
    setRangePreview(undefined);
    return true;
  }

  function finish(event: PointerEvent<HTMLInputElement>) {
    const origin = drag.current;
    if (!origin || origin.id !== event.pointerId) return;
    const time = pointerTime(event);
    const range = origin.kind === "range" ? dragSelection(origin.x, event.clientX, origin.time, time) : undefined;
    cancel();
    if (range) onRange?.(range);
    else {
      if (origin.kind === "range") onRange?.(undefined);
      onSeek(time);
    }
  }

  function slider(kind: Drag["kind"]) {
    return {
      onPointerDown: (event: PointerEvent<HTMLInputElement>) => start(event, kind),
      onPointerMove: move,
      onPointerUp: finish,
      onLostPointerCapture: (event: PointerEvent<HTMLInputElement>) => {
        if (drag.current?.id === event.pointerId) cancel();
      },
      onPointerCancel: (event: PointerEvent<HTMLInputElement>) => {
        if (drag.current?.id === event.pointerId) cancel();
      },
    };
  }

  return { viewport, canvas, position, seekPreview, rangePreview, zoom, changeZoom, visibleWindow, slider, cancel };
}
