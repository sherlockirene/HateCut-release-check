import type { Span } from "./timeline";

export const zoomStep = 1.25;
export const maxZoom = 128;

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));

export function timeAtPointer(x: number, rect: { left: number; width: number }, duration: number) {
  return rect.width > 0 ? clamp((x - rect.left) / rect.width, 0, 1) * duration : 0;
}

export function dragSelection(originX: number, x: number, originTime: number, time: number): Span | undefined {
  if (Math.abs(x - originX) < 4 || originTime === time) return;
  return { start: Math.min(originTime, time), end: Math.max(originTime, time) };
}

export function zoomAround(scale: number, factor: number, width: number, scroll: number, anchor: number) {
  const next = clamp(scale * factor, 1, maxZoom);
  return {
    scale: next,
    scroll: clamp((scroll + anchor) * next / scale - anchor, 0, width * (next - 1)),
  };
}

export function wheelZoom(delta: number, deltaMode: number) {
  const pixels = delta * (deltaMode === 1 ? 16 : deltaMode === 2 ? 240 : 1);
  return Math.exp(clamp(-pixels / 160, -1, 1));
}

const tickSteps = [.1, .2, .5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200];

export function rulerTicks(duration: number, width: number, scroll: number, visibleWidth: number) {
  if (!duration || !width || !visibleWidth) return [];
  const minStep = duration * 88 / width;
  const step = tickSteps.find((value) => value >= minStep) ?? Math.ceil(minStep / 3600) * 3600;
  const first = Math.max(0, Math.ceil((scroll * duration / width) / step));
  const last = Math.floor(Math.min(duration, (scroll + visibleWidth) * duration / width) / step);
  return Array.from({ length: Math.max(0, last - first + 1) }, (_, i) => Number(((first + i) * step).toFixed(3)));
}

export function rangeWithPoint(range: Span | undefined, time: number, point: keyof Span): Span {
  return point === "start"
    ? { start: time, end: Math.max(time, range?.end ?? time) }
    : { start: Math.min(time, range?.start ?? time), end: time };
}
