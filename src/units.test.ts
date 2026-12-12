import { describe, expect, it } from "vitest";
import { fromMm, isUnits, lengthText, lengthWithUnit, toMm } from "./units";

describe("project units", () => {
  it("converts between mm and inches", () => {
    expect(fromMm(25.4, "in")).toBeCloseTo(1, 12);
    expect(toMm(0.5, "in")).toBeCloseTo(12.7, 12);
    expect(fromMm(12.5, "mm")).toBe(12.5);
    expect(toMm(fromMm(17.3, "in"), "in")).toBeCloseTo(17.3, 12);
  });
  it("writes lengths with the unit and one more decimal for inches", () => {
    expect(lengthWithUnit(12.7, "mm")).toBe("12.70 mm");
    expect(lengthWithUnit(12.7, "in")).toBe("0.500 in");
    expect(lengthText(5.08, "in", 1)).toBe("0.20");
  });
  it("knows its units", () => {
    expect(isUnits("in")).toBe(true);
    expect(isUnits("yd")).toBe(false);
  });
});
