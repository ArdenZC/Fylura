import { afterEach, expect, it, vi } from "vitest";
import { fileManagementApi as api, type TreeSyncItem, type TransferPreview } from "../src/api/fileManagementApi";
import { executeSteps, planSteps } from "../src/views/fileLibrary/compare/treeSyncModel";

const row = (path: string, state: TreeSyncItem["state"] = "first", present: TreeSyncItem["present"] = [true, false], directory = false): TreeSyncItem =>
  ({ path, state, present, directory });

afterEach(() => vi.restoreAllMocks());

it("blocks descendants of excluded or type-conflicting directories and protects first contact", () => {
  const rows = [row("a", "first", [true, false], true), row("a/b", "first", [true, false], true), row("a/b/x"),
    row("c", "conflict", [true, true], true), row("c/d"), row("e", "first", [true, true]), row("f", "first", [false, true])];
  expect([...planSteps(rows, "both", true, false, new Set(["a"])).values()]).toEqual([{ index: 6, source: 1, action: "copy" }]);
  expect([...planSteps(rows, 0, false, false, new Set()).keys()]).toEqual([0, 1, 2]);
  expect([...planSteps(rows, 0, true, false, new Set()).keys()]).toEqual([0, 1, 2, 5]);
  expect(planSteps(rows, 0, true, true, new Set()).size).toBe(0);
});

it("uses the changed side and requires a distinct one-way mirror review", () => {
  const rows = [row("a", "changedRight", [true, true]), row("b", "changedLeft", [true, true]),
    row("c", "both", [true, true]), row("d", "deletedLeft", [false, true]), row("e", "deleteConflict", [false, true]),
    row("f", "deletedRight"), row("g", "unknown")];
  expect([...planSteps(rows, "both", true, false, new Set()).values()]).toEqual([
    { index: 0, source: 1, action: "copy_replace" }, { index: 1, source: 0, action: "copy_replace" },
  ]);
  expect([...planSteps(rows, 0, true, true, new Set()).keys()]).toEqual([3]);
  expect([...planSteps(rows, 1, true, true, new Set()).keys()]).toEqual([5]);
  expect(planSteps(rows, "both", true, true, new Set()).size).toBe(0);
});

it.each([0, 1] as const)("skips mirror removals below folders missing on side %i", source => {
  const deleted = source === 0 ? "deletedLeft" : "deletedRight";
  const present: TreeSyncItem["present"] = [source === 1, source === 0];
  const rows = [
    row("missing", deleted, present, true),
    row("missing/file", deleted, present),
    row("missing/nested", "first", present, true),
    row("missing/nested/file", deleted, present),
    // Shared parents are absent from the scan's differences.
    row("missing-other/file", deleted, present),
    row("root-file", deleted, present),
  ];
  expect([...planSteps(rows, source, false, true, new Set()).keys()]).toEqual([4, 5]);
  // Normal sync can create the missing parents before copying the files.
  const reverse = source === 0 ? 1 : 0;
  expect([...planSteps(rows, reverse, false, false, new Set()).values()].map(step => step.action))
    .toEqual(["create_directory", "copy", "create_directory", "copy", "copy", "copy"]);
});

it("keeps impossible removals out of preview and retry but retains genuine failures", async () => {
  const rows = [
    row("folder", "first", [false, true], true),
    row("folder/file", "deletedLeft", [false, true]),
    row("other/file", "deletedLeft", [false, true]),
  ];
  const preview = vi.spyOn(api, "previewTreeStep").mockRejectedValue(Error("stale"));
  const execute = vi.spyOn(api, "executeTransfer");
  const steps = [...planSteps(rows, 0, false, true, new Set()).values()];
  const result = await executeSteps("run", steps, () => false, vi.fn());
  expect(preview.mock.calls).toEqual([["run", 2, 0, true]]);
  expect(execute).not.toHaveBeenCalled();
  expect(result.retry).toEqual([{ index: 2, source: 0, action: "move_to_trash" }]);
});

it("does not resubmit successes after partial completion and cancellation", async () => {
  const preview = vi.spyOn(api, "previewTreeStep").mockImplementation(async (_, index) => ({
    id: String(index), rows: [{ preview: { operation_type: "copy" } }],
  } as TransferPreview));
  const execute = vi.spyOn(api, "executeTransfer").mockResolvedValue({ batch_id: "batch", logs: [{ status: "success" } as never] })
    .mockRejectedValueOnce(Error("lost device"));
  const steps = [...planSteps([row("a"), row("b"), row("c")], 0, false, false, new Set()).values()];
  const result = await executeSteps("run", steps, () => execute.mock.calls.length === 2, vi.fn());
  expect(result.retry).toEqual([steps[0]]);
  expect(result.remaining).toEqual([steps[2]]);
  await executeSteps("run", [...result.retry, ...result.remaining], () => false, vi.fn());
  expect(preview.mock.calls.map(args => args[1])).toEqual([0, 1, 0, 2]);
});

it("never executes a changed operation from an unexpected preview", async () => {
  vi.spyOn(api, "previewTreeStep").mockResolvedValue({ id: "bad", rows: [{ preview: { operation_type: "copy" } }] } as TransferPreview);
  const execute = vi.spyOn(api, "executeTransfer");
  const outcome = await executeSteps("run", [{ index: 1, source: 1, action: "move_to_trash" }], () => false, vi.fn());
  expect(outcome.failed.has(1)).toBe(true);
  expect(execute).not.toHaveBeenCalled();
});
