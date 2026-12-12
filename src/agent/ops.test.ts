import { describe, expect, it } from "vitest";
import { wantsPrintScene } from "./ops";

describe("shot scenes", () => {
  it("print and supports show the printed piece, model does not", () => {
    expect(wantsPrintScene("print")).toBe(true);
    expect(wantsPrintScene("supports")).toBe(true);
    expect(wantsPrintScene("model")).toBe(false);
    expect(wantsPrintScene(undefined)).toBe(false);
  });
});
