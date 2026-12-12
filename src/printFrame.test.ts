import { describe, expect, it } from "vitest";
import { orientOf, printPoint, unprintPoint, upOf, type Orient } from "./printFrame";

const o = (v: Partial<Orient> = {}): Orient => ({ tilt: 0, spin: 0, scale: 1, mirror: false, place: { x: 0, y: 0 }, ...v });
const close = (a: number[], b: number[]) => a.forEach((x, i) => expect(x).toBeCloseTo(b[i]!, 9));

describe("print frame", () => {
  it("orients the piece whether or not supports are enabled", () => {
    const pr = { tilt: 20, spin: 10, scale: 1.2, mirror: true, place: { x: 1, y: 2 }, supports: { enabled: false } } as never;
    expect(orientOf(pr)).toEqual({ tilt: 20, spin: 10, scale: 1.2, mirror: true, place: { x: 1, y: 2 } });
  });
  it("round-trips points through every part of the orientation", () => {
    const full = o({ tilt: 25, spin: 37, scale: 1.4, mirror: true, place: { x: 4, y: -3 } });
    close(unprintPoint(printPoint([3, -2, 5], full), full), [3, -2, 5]);
    close(unprintPoint(printPoint([3, -2, 5], o()), o()), [3, -2, 5]);
  });
  it("mirrors x, turns about Z, then tilts about X like the Rust side", () => {
    close(printPoint([1, 0, 0], o({ mirror: true })), [-1, 0, 0]);
    close(printPoint([1, 0, 0], o({ spin: 90 })), [0, 1, 0]);
    close(printPoint([0, 1, 0], o({ tilt: 90 })), [0, 0, 1]);
    close(printPoint([1, 1, 1], o({ scale: 2, place: { x: 1, y: 2 } })), [3, 4, 2]);
  });
  it("tells which way the print builds upwards", () => {
    close(upOf({ tilt: 30, spin: 0, mirror: false }), [0, 0.5, Math.cos(Math.PI / 6)]);
    close(upOf({ tilt: 30, spin: 90, mirror: false }), [0.5, 0, Math.cos(Math.PI / 6)]);
    close(upOf({ tilt: 30, spin: 90, mirror: true }), [-0.5, 0, Math.cos(Math.PI / 6)]);
  });
});
