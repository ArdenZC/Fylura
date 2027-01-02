import { describe, expect, it } from "vitest";

import { folderNameLike, joinPathLike, normalizePathLike, pathDirLike, samePathLike } from "../src/utils/viewHelpers";
import { normalizeScopePaths, scopeKey } from "../src/views/cleanup/cleanupModel";

describe("path identity", () => {
  it("compares Windows drive paths case-insensitively", () => {
    expect(samePathLike("C:\\Users\\Zen\\Report.md", "c:/users/zen/report.md")).toBe(true);
  });

  it("preserves case for POSIX paths", () => {
    expect(normalizePathLike("/home/zen/Report.md")).toBe("/home/zen/Report.md");
    expect(samePathLike("/home/zen/Report.md", "/home/zen/report.md")).toBe(false);
  });

  it("does not reuse a cleanup review across different POSIX roots", () => {
    const literal = "/data/a\\b";
    const nested = "/data/a/b";
    expect(scopeKey([literal])).not.toBe(scopeKey([nested]));
    expect(normalizeScopePaths([literal, literal + "/", nested])).toEqual([literal, nested]);
    expect(scopeKey(["\\\\?\\UNC\\nas\\volume\\data"])).toBe(scopeKey(["//nas/volume/data"]));
  });

  it("keeps literal components when deriving preview names and parents", () => {
    const directory = "/data/a\\b\\";
    const leaf = "doc\\name";
    const full = directory + "/" + leaf;
    expect(pathDirLike(full)).toBe(directory);
    expect(folderNameLike(full)).toBe(leaf);
    expect(joinPathLike(directory, leaf)).toBe(full);
    expect(pathDirLike("/doc")).toBe("/");
    expect(pathDirLike("C:\\doc")).toBe("C:\\");
    expect(normalizePathLike("/")).toBe("/");
    expect(samePathLike("C:\\", "c:/")).toBe(true);
    expect(samePathLike("C:/", "C:")).toBe(false);
  });
});
