import { describe, expect, it } from "vitest";
import { panShift } from "./pan";

describe("panShift", () => {
  const min: [number, number, number] = [0, 0, 0];
  const max: [number, number, number] = [10, 10, 10];
  it("leaves a target inside the grown box alone", () => {
    expect(panShift([5, 5, 5], min, max, 3)).toEqual([0, 0, 0]);
    expect(panShift([12, -2, 13], min, max, 3)).toEqual([0, 0, 0]);
  });
  it("pulls a target that left the grown box back to its edge", () => {
    expect(panShift([20, 5, 5], min, max, 3)).toEqual([-7, 0, 0]);
    expect(panShift([5, -10, 40], min, max, 3)).toEqual([0, 7, -27]);
  });
});
