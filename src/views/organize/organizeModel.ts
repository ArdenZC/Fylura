import type { LibraryScope, OperationLog } from "../../types/domain";
import type { OrganizationPlanGroupSummary } from "../../types/domain";
import { normalizeProposedFileNameExtension } from "../../utils/fileNaming";
import { normalizePathLike } from "../../utils/viewHelpers";

export type OrganizeNameError = "empty" | "reserved" | "unsafe" | "extension";

export interface OperationResultSummary {
  success: number;
  skipped: number;
  failed: number;
  restorable: number;
}
export type OperationResultState = "success" | "partial" | "failed" | "canceled" | "no-changes";

export type OrganizationGroupInclusionState = "none" | "partial" | "all";
export type OrganizationGroupInclusionAction = "accepted" | "undecided" | null;

export function organizationGroupInclusionState(
  group: Pick<OrganizationPlanGroupSummary, "itemCount" | "acceptedCount" | "excludedCount">
): OrganizationGroupInclusionState {
  if (group.itemCount <= 0) return "none";
  if (group.acceptedCount >= group.itemCount && group.excludedCount === 0) return "all";
  return group.acceptedCount > 0 ? "partial" : "none";
}

export function organizationGroupInclusionAction(
  group: Pick<OrganizationPlanGroupSummary, "itemCount" | "acceptedCount" | "excludedCount" | "groupActions">
): OrganizationGroupInclusionAction {
  const state = organizationGroupInclusionState(group);
  if (state === "all") return group.groupActions.canClearAll ? "undecided" : null;
  if (state === "partial") {
    if (group.groupActions.canAcceptAll) return "accepted";
    return group.groupActions.canClearAll ? "undecided" : null;
  }
  return group.itemCount > 0 && group.groupActions.canAcceptAll ? "accepted" : null;
}

export interface OrganizationPlanMetricSummary {
  executableItemCount: number;
  executableCountSource: "plan-summary" | "dry-run";
  targetDirectoryCount: number | null;
  conflictCount: number | null;
}

export function organizationPlanMetricSummary(
  plan: { id: string; revision: number; summary: { remainingExecutable: number } },
  dryRun: { planId: string; planRevision: number; executableCount: number } | null,
  groups: readonly Pick<OrganizationPlanGroupSummary, "targetDirectory" | "conflictCount">[],
  groupsComplete: boolean
): OrganizationPlanMetricSummary {
  const currentDryRun = dryRun?.planId === plan.id && dryRun.planRevision === plan.revision ? dryRun : null;
  return {
    executableItemCount: currentDryRun?.executableCount ?? plan.summary.remainingExecutable,
    executableCountSource: currentDryRun ? "dry-run" : "plan-summary",
    targetDirectoryCount: groupsComplete
      ? new Set(groups.map((group) => group.targetDirectory).filter((directory): directory is string => Boolean(directory))).size
      : null,
    conflictCount: groupsComplete ? groups.reduce((total, group) => total + group.conflictCount, 0) : null
  };
}

export function organizeScopeKey(scope: LibraryScope): string {
  if (scope.kind === "all") return "all";
  return `${scope.kind}:${scope.roots.map(normalizePathLike).sort().join("|")}`;
}

export function validateOrganizeFileName(name: string): OrganizeNameError | null {
  const trimmed = name.trim();
  if (!trimmed) return "empty";
  if (
    trimmed === "."
    || trimmed === ".."
    || trimmed.includes("..")
    || name.endsWith(".")
    || name.endsWith(" ")
    || /[\u0000-\u001f/\\<>:"|?*]/.test(trimmed)
  ) return "unsafe";
  const stem = trimmed.split(".")[0]?.toLowerCase() ?? "";
  if (/^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/.test(stem)) return "reserved";
  return null;
}

export function validateOrganizeFileNameForOriginal(originalName: string, name: string): OrganizeNameError | null {
  const validation = validateOrganizeFileName(name);
  if (validation) return validation;
  return normalizeProposedFileNameExtension(originalName, name).error;
}

export function summarizeOperationLogs(logs: readonly OperationLog[]): OperationResultSummary {
  return {
    success: logs.filter((log) => log.status === "success").length,
    skipped: logs.filter((log) => log.status === "skipped").length,
    failed: logs.filter((log) => log.status === "failed").length,
    restorable: logs.filter((log) => log.status === "success" && (log.can_restore || log.can_undo)).length
  };
}

export function operationResultState(summary: OperationResultSummary, apiFailed = false): OperationResultState {
  if (apiFailed && summary.success === 0) return "failed";
  if (summary.success > 0 && (summary.failed > 0 || summary.skipped > 0)) return "partial";
  if (summary.success > 0) return "success";
  if (summary.failed > 0) return "failed";
  if (summary.skipped > 0) return "canceled";
  return "no-changes";
}
