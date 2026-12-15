import { expect, it } from "vitest";
import { connectorLayout } from "./MoveTraceLink";

it("clips the link to the actual manuscript viewport and identifies the offscreen endpoint", () => {
  const viewport = { top: 100, bottom: 500 };
  expect(connectorLayout(200, 320, viewport)).toEqual({ origin: 200, destination: 320, offscreen: null });
  expect(connectorLayout(630, 200, viewport)).toEqual({ origin: 480, destination: 200, offscreen: { end: "origin", direction: "down" } });
  expect(connectorLayout(200, 40, viewport)).toEqual({ origin: 200, destination: 120, offscreen: { end: "destination", direction: "up" } });
  expect(connectorLayout(45, 600, viewport)).toBeNull();
});
