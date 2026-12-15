import { placeSelectionTools } from "../selection/SelectionTools";

type Point = { x: number; y: number };
type Size = { width: number; height: number };
type Bounds = Size & { left: number; top: number };
type Anchor = { left: number; top: number; bottom: number; width: number };

export function placeReview(bounds: Bounds, popup: Size, anchor?: Anchor, dragged?: Point): Point {
  const left = anchor ? anchor.left - bounds.left : bounds.width / 2;
  const position = placeSelectionTools({
    left, right: left + (anchor?.width ?? 0),
    top: anchor ? anchor.top - bounds.top : 0,
    bottom: anchor ? anchor.bottom - bounds.top : 0,
  }, popup, bounds);
  const { x, y } = dragged ?? { x: position.left, y: position.top };
  return {
    x: Math.max(8, Math.min(x, bounds.width - popup.width - 8)),
    y: Math.max(8, Math.min(y, bounds.height - popup.height - 8)),
  };
}
