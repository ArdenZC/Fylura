import { describe, expect, it } from "vitest";
import {
  organizationGroupInclusionAction,
  organizationGroupInclusionState,
  organizationPlanMetricSummary
} from "../src/views/organize/organizeModel";

function group(overrides: Partial<{
  itemCount: number;
  acceptedCount: number;
  excludedCount: number;
  canAcceptAll: boolean;
  canKeepAll: boolean;
  canClearAll: boolean;
  targetDirectory: string | null;
  conflictCount: number;
}> = {}) {
  return {
    itemCount: 10,
    acceptedCount: 0,
    excludedCount: 0,
    targetDirectory: "D:/Target",
    conflictCount: 0,
    groupActions: {
      canAcceptAll: true,
      canKeepAll: true,
      canClearAll: true,
      ...("canAcceptAll" in overrides ? { canAcceptAll: overrides.canAcceptAll } : {}),
      ...("canKeepAll" in overrides ? { canKeepAll: overrides.canKeepAll } : {}),
      ...("canClearAll" in overrides ? { canClearAll: overrides.canClearAll } : {})
    },
    ...overrides
  };
}

describe("organization audit semantics", () => {
  it("models none, partial and all inclusion from backend decision counts", () => {
    const none = group();
    const partial = group({ acceptedCount: 3 });
    const full = group({ acceptedCount: 10 });
    const partialWithExclusions = group({ acceptedCount: 3, excludedCount: 4 });
    const allKept = group({ excludedCount: 10, canAcceptAll: false });
    const blocked = group({ canAcceptAll: false, canClearAll: false, canKeepAll: false });

    expect(organizationGroupInclusionState(none)).toBe("none");
    expect(organizationGroupInclusionAction(none)).toBe("accepted");
    expect(organizationGroupInclusionState(partial)).toBe("partial");
    expect(organizationGroupInclusionAction(partial)).toBe("accepted");
    expect(organizationGroupInclusionState(full)).toBe("all");
    expect(organizationGroupInclusionAction(full)).toBe("undecided");
    expect(organizationGroupInclusionState(partialWithExclusions)).toBe("partial");
    expect(organizationGroupInclusionState(allKept)).toBe("none");
    expect(organizationGroupInclusionAction(allKept)).toBeNull();
    expect(organizationGroupInclusionAction(blocked)).toBeNull();
    expect(organizationGroupInclusionAction(group({ acceptedCount: 10, canClearAll: false }))).toBeNull();
  });

  it("uses a matching revision Dry Run and withholds partial group totals", () => {
    const plan = { id: "plan-a", revision: 8, summary: { remainingExecutable: 4 } };
    const page = [
      group({ targetDirectory: "D:/Photos", conflictCount: 2 }),
      group({ targetDirectory: "D:/Photos", conflictCount: 1 }),
      group({ targetDirectory: "D:/Documents", conflictCount: 0 })
    ];

    expect(organizationPlanMetricSummary(plan, { planId: "plan-a", planRevision: 7, executableCount: 99 }, page, false))
      .toEqual({ executableItemCount: 4, executableCountSource: "plan-summary", targetDirectoryCount: null, conflictCount: null });
    expect(organizationPlanMetricSummary(plan, { planId: "plan-a", planRevision: 8, executableCount: 2 }, page, false))
      .toEqual({ executableItemCount: 2, executableCountSource: "dry-run", targetDirectoryCount: null, conflictCount: null });
    expect(organizationPlanMetricSummary(plan, null, page, true))
      .toEqual({ executableItemCount: 4, executableCountSource: "plan-summary", targetDirectoryCount: 2, conflictCount: 3 });
  });
});
