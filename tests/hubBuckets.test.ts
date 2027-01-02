import { describe, it, expect } from "vitest";
import * as fs from "node:fs";
import * as path from "node:path";
import { validateOrganizeFileName, operationResultState, summarizeOperationLogs } from "../src/views/organize/organizeModel";

describe("Organization plan and operation outcomes", () => {
  it("rejects unsafe and reserved destination names", () => {
    expect(validateOrganizeFileName("report.txt")).toBeNull();
    expect(validateOrganizeFileName("../report.txt")).toBe("unsafe");
    expect(validateOrganizeFileName("CON.txt")).toBe("reserved");
    expect(validateOrganizeFileName("folder/report.txt")).toBe("unsafe");
    expect(validateOrganizeFileName("report.txt ")).toBe("unsafe");
    expect(validateOrganizeFileName("report.")).toBe("unsafe");
  });

  it("distinguishes complete, partial, failed, canceled, and empty execution results", () => {
    expect(operationResultState({ success: 2, skipped: 0, failed: 0, manualReview: 0, pending: 0, restorable: 0 })).toBe("success");
    expect(operationResultState({ success: 1, skipped: 1, failed: 0, manualReview: 0, pending: 0, restorable: 0 })).toBe("partial");
    expect(operationResultState({ success: 0, skipped: 0, failed: 2, manualReview: 0, pending: 0, restorable: 0 })).toBe("failed");
    expect(operationResultState({ success: 0, skipped: 2, failed: 0, manualReview: 0, pending: 0, restorable: 0 })).toBe("canceled");
    expect(operationResultState({ success: 0, skipped: 0, failed: 0, manualReview: 0, pending: 0, restorable: 0 })).toBe("no-changes");
    expect(operationResultState({ success: 0, skipped: 0, failed: 0, manualReview: 0, pending: 0, restorable: 0 }, true)).toBe("failed");
  });

  it("treats review and pending results as unresolved even when a stale flag still permits undo", () => {
    const done = operationLog("ok", "success", true);
    const review = { ...done, id: "review", status: "manual_review" as const };
    const pending = { ...done, id: "pending", status: "pending" as const };
    expect(operationResultState(summarizeOperationLogs([review]))).toBe("manual_review");
    expect(operationResultState(summarizeOperationLogs([pending]))).toBe("pending");
    expect(operationResultState(summarizeOperationLogs([done]), true)).toBe("partial");
    const mixed = summarizeOperationLogs([done, review, pending, { ...done, restore_status: "manual_review" }]);
    expect(mixed).toEqual({ success: 1, failed: 0, skipped: 0, manualReview: 2, pending: 1, restorable: 1 });
    expect(operationResultState(mixed)).toBe("partial");
  });

  it("reports restorable results only from successful reversible logs", () => {
    const logs = [operationLog("restorable", "success", true), operationLog("fixed", "success", false), operationLog("failed", "failed", true)];
    expect(summarizeOperationLogs(logs)).toEqual({ success: 2, skipped: 0, failed: 1, manualReview: 0, pending: 0, restorable: 1 });
  });

  it("routes Organize Files directly to the durable plan view and removes engineering controls", () => {
    const appShell = fs.readFileSync(path.join(process.cwd(), "src/components/AppShell.tsx"), "utf8");
    const view = fs.readFileSync(path.join(process.cwd(), "src/views/organize/OrganizeSuggestionsView.tsx"), "utf8");
    expect(fs.existsSync(path.join(process.cwd(), "src/views/hub/HubView.tsx"))).toBe(false);
    expect(appShell).toContain("../views/organize/OrganizeSuggestionsView");
    expect(view).toContain("useOrganizationPlanStore");
    expect(view).toContain("analyzeMissing");
    expect(view).not.toContain("useOrganizeDecisionStore");
    expect(view).not.toContain("loadOrganizeQueue");
    expect(view).not.toMatch(/temperature|top_p|modelName|endpoint/i);
    expect(view).not.toContain("window.confirm");
  });
});

function operationLog(id: string, status: "success" | "failed" | "skipped", canRestore: boolean) {
  return { id, batch_id: "batch", operation_type: "move", source_path: "C:/a", target_path: "C:/b", old_name: "a", new_name: "b", status, error_message: null, created_at: "2026-07-12T00:00:00Z", can_undo: canRestore, path_before: "C:/a", path_after: "C:/b", name_before: "a", name_after: "b", can_restore: canRestore, restored_at: null, restore_status: "not_restored" as const, restore_error: null };
}
