import { refreshRenamedSelection, sameJournalLibraryPath } from "./renameSelectionRefresh";
import { explicitSingleSelectionId, useFileLibrarySelectionStore } from "../useFileLibraryV2Store";
import { tauriApi } from "../../api/tauriApi";
import type { OperationLog } from "../../types/domain";
import {
  createRestoreExecutionIntent,
  resolveOperationRestoreSelection,
  resolveRestoreExecutionIds,
  restoreIntentMatchesResolution,
  type RestoreExecutionIntent
} from "../../views/history/historyModel";
import type { RestoreConfirmationOutcome } from "../useOperationQueueStore";
import { useAppStore } from "../useAppStore";
import { refreshManagedViews } from "../managedScope";
import type { OperationQueueControllerContext } from "./controllerTypes";
import { mergeOperationLogs } from "./selectors";
import {
  createRestoreSessionId,
  currentT,
  localizedRestoreError,
  summarizeOperationRestore
} from "./restoreIntentResolver";

export async function prepareOperationRestoreIntent(
  { get, set }: OperationQueueControllerContext,
  selectedIds: ReadonlySet<string> | readonly string[]
): Promise<RestoreExecutionIntent | null> {
  const t = currentT();
  const requestedIds = [...new Set(selectedIds instanceof Set ? [...selectedIds] : selectedIds)];
  if (get().activeOperationKind || get().cleanupRestoreJobId) return null;
  const preparation = createRestoreSessionId("operation_logs");
  set({ restoreIntent: null, restorePreparationId: requestedIds.length ? preparation : null });
  if (!requestedIds.length) return null;
  try {
    const authoritativeLogs = await tauriApi.getOperationLogsByIds(requestedIds);
    if (get().restorePreparationId !== preparation) return null;
    const resolution = resolveOperationRestoreSelection(authoritativeLogs, requestedIds);
    const intent = createRestoreExecutionIntent(
      "operation_logs",
      resolution,
      preparation
    );
    set({
      restoreIntent: intent,
      restorePreparationId: null,
      restoreError: resolution.executableCount ? "" : t("restoreNoExecutableSelected"),
      restoreTechnicalError: "",
      lastRestoreResult: [],
      lastRestoreSummary: null,
      cleanupRestoreResult: null,
      cleanupRestoreError: ""
    });
    return resolution.executableCount ? intent : null;
  } catch (error) {
    if (get().restorePreparationId !== preparation) return null;
    const copy = localizedRestoreError(error, t);
    set({ restorePreparationId: null, restoreError: copy.message, restoreTechnicalError: copy.technical });
    useAppStore.getState().showError(copy.message);
    return null;
  }
}

export async function confirmOperationRestore(
  { get, set }: OperationQueueControllerContext,
  sessionId: string
): Promise<RestoreConfirmationOutcome<OperationLog[]>> {
  const t = currentT();
  const intent = get().restoreIntent;
  if (!intent || intent.source !== "operation_logs" || intent.sessionId !== sessionId) {
    const message = t("historyRestoreSessionExpired");
    set({ restoreError: message, restoreTechnicalError: "" });
    return { status: "rejected", message };
  }

  const expired = { status: "rejected", message: t("historyRestoreSessionExpired") } as const;
  const available = () => get().restoreIntent === intent && !get().activeOperationKind && !get().cleanupRestoreJobId;
  if (!available()) return expired;
  let authoritativeLogs: OperationLog[];
  try {
    authoritativeLogs = await tauriApi.getOperationLogsByIds([...intent.selectedIds]);
    if (!available()) return expired;
  } catch (error) {
    if (!available()) return expired;
    const copy = localizedRestoreError(error, t);
    set({ restoreError: copy.message, restoreTechnicalError: copy.technical });
    useAppStore.getState().showError(copy.message);
    return { status: "rejected", message: copy.message };
  }

  const resolution = resolveOperationRestoreSelection(authoritativeLogs, intent.selectedIds);
  if (!restoreIntentMatchesResolution(intent, resolution)) {
    const nextIntent = createRestoreExecutionIntent(
      "operation_logs",
      resolution,
      createRestoreSessionId("operation_logs"),
      Date.now(),
      intent.revision + 1
    );
    set({ restoreIntent: nextIntent, restoreError: t("historyRestoreEligibilityChanged"), restoreTechnicalError: "" });
    return { status: "stale", intent: nextIntent };
  }

  const actualIds = resolveRestoreExecutionIds(intent.selectedIds, intent, resolution.executableIds);
  const logsById = new Map(resolution.executable.map((log) => [log.id, log]));
  const logs = actualIds.map((id) => logsById.get(id)).filter((log): log is OperationLog => Boolean(log));
  if (!logs.length) {
    const message = t("restoreNoExecutableSelected");
    set({ restoreError: message });
    return { status: "rejected", message };
  }

  const owner = Symbol("restore");
  set({
    operationOwner: owner, activeOperationKind: "restore",
    isOperationCanceling: false,
    restoreError: "",
    restoreTechnicalError: "",
    lastRestoreResult: [],
    lastRestoreSummary: null,
    operationProgress: {
      kind: "restore",
      batchId: logs[0]?.batch_id ?? "",
      processed: 0,
      total: logs.length,
      currentPath: logs[0]?.path_after ?? ""
    }
  });

  try {
    if (get().restoreIntent !== intent || get().activeOperationKind !== "restore" || get().isOperationCanceling) return expired;
    const result = await tauriApi.restoreMoves(logs);
    if (get().operationOwner !== owner) return { status: "executed", value: result.logs };
    const updatedById = new Map(result.logs.map((log) => [log.id, log]));
    const summary = summarizeOperationRestore(result.logs, intent.excludedCount);
    set((state) => ({
      operationLogs: mergeOperationLogs(
        state.operationLogs.map((log) => updatedById.get(log.id) ?? log),
        result.logs
      ),
      lastRestoreResult: result.logs,
      lastRestoreSummary: summary,
      restoreIntent: null,
      restoreError: "",
      restoreTechnicalError: ""
    }));
    for (const log of result.logs.filter((item) => (item.operation_type === "rename" || item.operation_type === "move" || item.operation_type === "move_rename") && item.restore_status === "restored")) {
      const selectedId = explicitSingleSelectionId(useFileLibrarySelectionStore.getState().selection);
      if (selectedId && sameJournalLibraryPath(selectedId, log.path_after)) await refreshRenamedSelection(selectedId, log.path_before);
    }
    await refreshManagedViews().catch(() => undefined);
    const previewScope = get().previewScope;
    if (previewScope) await get().refreshPreviewsForScope(previewScope).catch(() => undefined);
    if (summary.canceled > 0 && summary.restored === 0 && summary.failed === 0 && summary.missing === 0) {
      useAppStore.getState().showSuccess(t("operationCanceled"));
    } else if (summary.failed > 0 || summary.missing > 0 || summary.canceled > 0) {
      const message = t("historyRestorePartialResult")
        .replace("{restored}", summary.restored.toLocaleString())
        .replace("{failed}", summary.failed.toLocaleString())
        .replace("{missing}", summary.missing.toLocaleString())
        .replace("{canceled}", summary.canceled.toLocaleString());
      useAppStore.getState().showError(message);
    } else {
      useAppStore.getState().showSuccess(`${t("restored")}: ${summary.restored.toLocaleString()}`);
    }
    return { status: "executed", value: result.logs };
  } catch (error) {
    if (get().operationOwner !== owner) return expired;
    const copy = localizedRestoreError(error, t);
    set({ restoreError: copy.message, restoreTechnicalError: copy.technical });
    useAppStore.getState().showError(copy.message);
    return { status: "rejected", message: copy.message };
  } finally {
    if (get().operationOwner === owner) set({ operationOwner: null, activeOperationKind: null, isOperationCanceling: false, operationProgress: null });
  }
}
