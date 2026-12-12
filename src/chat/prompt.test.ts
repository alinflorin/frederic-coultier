import { describe, expect, it } from "vitest";
import { lineChange } from "./prompt";

describe("lines changed in a turn", () => {
  it("counts nothing for the same source", () => {
    expect(lineChange("a\nb\nc", "a\nb\nc")).toEqual({ added: 0, removed: 0 });
  });
  it("counts added and removed lines", () => {
    expect(lineChange("a\nb\nc", "a\nB\nc\nd")).toEqual({ added: 2, removed: 1 });
  });
  it("counts a repeated line as many times as it changed", () => {
    expect(lineChange("x\nx\nx", "x")).toEqual({ added: 0, removed: 2 });
    expect(lineChange("x", "x\nx\nx")).toEqual({ added: 2, removed: 0 });
  });
  it("sees a line that only moved as unchanged", () => {
    expect(lineChange("a\nb", "b\na")).toEqual({ added: 0, removed: 0 });
  });
});
