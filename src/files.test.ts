import { describe, expect, it } from "vitest";
import { engineOf, filesKey, fullKey, isTestFile, languageOf, mainFile, modelFiles, partColor, testNameOf, testSubject, withScad } from "./files";

const f = (name: string, text = "x") => ({ name, text });

describe("test files", () => {
  it("are told apart by .test before an engine ending", () => {
    expect(isTestFile("ring.test.scad")).toBe(true);
    expect(isTestFile("Ring.TEST.manifold.js")).toBe(true);
    expect(isTestFile("ring.scad")).toBe(false);
    expect(isTestFile("contest.scad")).toBe(false);
    expect(isTestFile("ring.test.js")).toBe(false);
    expect(testSubject("ring.test.occt.js")).toBe("ring.occt.js");
    expect(testNameOf("ring.truck.js")).toBe("ring.test.truck.js");
    expect(testNameOf("ring.test.scad")).toBeUndefined();
  });

  it("are no part of the model: not the main file, not a colour, not in the key", () => {
    const files = [f("ring.test.scad"), f("ring.scad"), f("gem.manifold.js")];
    expect(mainFile(files)).toBe("ring.scad");
    expect(modelFiles(files).map((x) => x.name)).toEqual(["ring.scad", "gem.manifold.js"]);
    expect(partColor(files, "ring.test.scad", "#fff")).toBeNull();
    expect(partColor(files, "gem.manifold.js", "#fff")).not.toBeNull();
    expect(withScad(files, (t) => t + "!").find((x) => x.name === "ring.scad")?.text).toBe("x!");
    const edited = [f("ring.test.scad", "changed"), ...files.slice(1)];
    expect(filesKey(edited)).toBe(filesKey(files));
    expect(fullKey(edited)).not.toBe(fullKey(files));
  });
});

describe("Sculta files", () => {
  it("are an engine of their own, with a language of their own", () => {
    expect(engineOf("flange.sculta")?.id).toBe("sculta");
    expect(engineOf(".sculta")).toBeUndefined();
    expect(languageOf("Flange.SCULTA")).toBe("sculta");
    expect(testSubject("flange.test.sculta")).toBe("flange.sculta");
    expect(testNameOf("flange.sculta")).toBe("flange.test.sculta");
  });
});
