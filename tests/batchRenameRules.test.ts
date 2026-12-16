import { describe, expect, it } from "vitest";
import { applyRules, newRule, renamePages, ruleError } from "../src/views/fileLibrary/library/batchRenameRules";

describe("Ordered batch rename drafts", () => {
  it("keeps the final extension independent from earlier stem edits and expands captures", () => {
    const rules = [
      { ...newRule("regex"), text: "(.*)-(\\d+)", replacement: "$2.$1" },
      { ...newRule("prefix"), text: "🌸" },
      { ...newRule("insert"), offset: "1", text: "春" },
      { ...newRule("remove"), offset: "2" },
      { ...newRule("slice"), offset: "1", count: "8" },
      newRule("upper"),
      { ...newRule("suffix"), text: "-ok" },
      { ...newRule("extension"), text: "jpeg" }
    ];
    expect(applyRules({ name: "Lake-24.jpg" }, 0, rules)).toEqual({ name: "春4.LAKE-ok.jpeg" });
    expect(applyRules({ name: "Trip.2025", isDirectory: true }, 0, [newRule("lower"), rules[7]!]))
      .toEqual({ name: "trip.2025" });
  });

  it("uses actual UTC dates and blocks missing metadata", () => {
    expect(applyRules({ name: ".env", modifiedAt: 1704067200 }, 0, [newRule("modifiedAt")]))
      .toEqual({ name: "2024-01-01 .env" });
    expect(applyRules({ name: ".env" }, 0, [newRule("createdAt")])).toEqual({ error: "renameNoDate" });
    expect(ruleError({ ...newRule("regex"), text: "(" })).toBe("libraryBatchRenamePatternInvalid");
    expect(ruleError({ ...newRule(), step: "0" })).toBe("libraryBatchRenameNumberInvalid");
    expect(ruleError({ ...newRule("slice"), count: "-1" })).toBe("renameRange");
  });

  it.each([500, 1000, 10000])("pages %i drafts in order and stops between pages", count => {
    const files = Array.from({ length: count }, (_, i) => ({ name: "a" + i + ".txt" }));
    const rules = [{ ...newRule(), step: "3" }, { ...newRule("suffix"), text: "-final" }];
    let seen = 0;
    for (const page of renamePages(files, rules)) {
      expect(page.length).toBeLessThanOrEqual(100);
      seen += page.length;
      expect(page.at(-1)?.name).toBe((1 + 3 * (seen - 1)) + " a" + (seen - 1) + "-final.txt");
    }
    expect(seen).toBe(count);
    const controller = new AbortController();
    const pages = renamePages(files, rules, controller.signal);
    expect(pages.next().done).toBe(false);
    controller.abort();
    expect(pages.next().done).toBe(true);
  });
});
