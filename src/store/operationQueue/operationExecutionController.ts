import { refreshRenamedSelection, sameJournalLibraryPath } from "./renameSelectionRefresh";
import { manualMoveDestinationDirectory } from "../../api/operationApi";
import { tauriApi } from "../../api/tauriApi";
import { makeTranslator } from "../../i18n";
import type {
  OperationLog,
  OperationPreview,
  OperationPreviewResult,
  RuleExecutionSummary
} from "../../types/domain";
import { applyPreviewNameOverride, localizedStableError, readableError } from "../../utils/viewHelpers";
import { useAppStore } from "../useAppStore";
import { useManagedScope, refreshManagedViews } from "../managedScope";
import { resolveLegacyLibraryScope } from "../useFileLibraryV2Store";
import { useRulesStore } from "../useRulesStore";
import {
  MAX_OPERATION_LOGS,
  distinctPreviews, mergeOperationLogs,
  requiresExplicitMaterialization,
  resolveExecutableSelectedPreviews,
  type PreviewExecutionIntent
} from "./selectors";
import type { OperationQueueControllerContext } from "./controllerTypes";

function isAuthoritativePreviewStale(error: unknown) {
  return /operation_preview_stale|authoritative preview/i.test(readableError(error));
}

function mergeRefreshedPreviews(
  result: OperationPreviewResult,
  additionalPreviews: OperationPreview[]
): OperationPreviewResult {
  const previews = [...result.previews];
  const indexById = new Map(previews.map((preview, index) => [preview.id, index]));
  let added = 0;
  for (const preview of additionalPreviews) {
    const existingIndex = indexById.get(preview.id);
    if (existingIndex === undefined) {
      indexById.set(preview.id, previews.length);
      previews.push(preview);
      added += 1;
    } else {
      previews[existingIndex] = preview;
    }
  }
  return {
    ...result,
    previews,
    total: result.total + added,
    limit: Math.max(result.limit, previews.length)
  };
}

async function reacquireStaleOperationPreviews(
  { get }: OperationQueueControllerContext,
  staleOperations: OperationPreview[],
  requestId: number
) {
  const state = get();
  const isCurrent = () => get().previewRequestId === requestId && get().operationOwner === state.operationOwner;
  const previewScope = state.previewScope ?? useManagedScope.getState().scope;
  const ordinaryOperations = staleOperations.filter(
    (operation) => operation.operation_type !== "permanent_delete" && !operation.id.startsWith("op-manual-rename-") && !operation.id.startsWith("op-manual-move-")
  );
  const permanentFileIds = [
    ...new Set(
      staleOperations
        .filter((operation) => operation.operation_type === "permanent_delete")
        .map((operation) => operation.fileId)
    )
  ];

  let refreshedOrdinary: OperationPreviewResult | null = null;
  if (ordinaryOperations.length) {
    refreshedOrdinary = state.previewScope && state.previewSelection
      ? await tauriApi.getOperationPreviewsForSelection(state.previewSelection)
      : await tauriApi.getOperationPreviewsForScope(previewScope);
    if (!isCurrent()) return false;
  }

  const explicitRenames = staleOperations.filter(operation => operation.id.startsWith("op-manual-rename-explicit-"));
  const manualRenames = staleOperations.filter(operation => operation.id.startsWith("op-manual-rename-") && !operation.id.startsWith("op-manual-rename-explicit-"));
  const explicit = explicitRenames.length ? await tauriApi.getManualRenameOperationPreviews(
    explicitRenames.map(operation => ({ fileId: operation.fileId, name: operation.new_name }))
  ) : [];
  if (!isCurrent()) return false;
  if (explicit.length !== explicitRenames.length) throw new Error("operation_preview_stale");
  const manualMoves = staleOperations.filter((operation) => operation.id.startsWith("op-manual-move-"));
  if (!explicit.length && !permanentFileIds.length && !manualRenames.length && !manualMoves.length) {
    if (refreshedOrdinary) get().setPreviewResult(refreshedOrdinary, previewScope, state.previewSelection);
    return true;
  }

  const refreshedPermanent = await Promise.all(
    [...explicit.map(result => {
      if ("Err" in result) throw new Error(result.Err);
      return result.Ok;
    }), ...permanentFileIds.map((fileId) => tauriApi.getPermanentDeleteOperationPreview(fileId)),
      ...manualRenames.map((operation) => tauriApi.getManualRenameOperationPreview(operation.fileId, operation.new_name)),
      ...manualMoves.map((operation) => tauriApi.getManualMoveOperationPreview(operation.fileId, manualMoveDestinationDirectory(operation), operation.new_name))]
  );
  if (!isCurrent()) return false;
  if (refreshedOrdinary) {
    get().setPreviewResult(
      mergeRefreshedPreviews(refreshedOrdinary, refreshedPermanent),
      previewScope,
      state.previewSelection
    );
    return true;
  }

  const previews = distinctPreviews(refreshedPermanent);
  get().setPreviewResult(
    {
      previews,
      total: previews.length,
      limit: previews.length,
      offset: 0,
      truncated: false,
      hasMore: false
    },
    previewScope,
    state.previewSelection
  );
  return true;
}

export async function runDispatch(
  { get }: OperationQueueControllerContext,
  confirmed: boolean
): Promise<RuleExecutionSummary> {
  const t = makeTranslator(useAppStore.getState().language);
  if (!confirmed) {
    return { scanned: 0, updated: 0, skipped: 0, needsConfirmation: 0 };
  }
  try {
    const scope = useManagedScope.getState().scope;
    const durableScope = await resolveLegacyLibraryScope(scope);
    const { summary, partial } = await tauriApi.executeRulesForScopeV2(
      durableScope,
      useRulesStore.getState().catalogRevision,
      "inbox_only",
      true
    );
    if (partial) {
      const warning = t(partial.failedBatch == null ? "automationRunRevalidation" : "automationRunPartial")
        .replace("{updated}", String(summary.updated))
        .replace("{revision}", String(partial.committedLibraryRevision))
        .replace("{batch}", String(partial.failedBatch));
      const refresh = await Promise.allSettled([refreshManagedViews(), get().refreshPreviewsForScope(scope)]);
      useAppStore.getState().showError(refresh.some((reply) => reply.status === "rejected")
        ? [warning, t("fmRefreshFailed")].join(" · ") : warning);
      return summary;
    }
    await refreshManagedViews();
    await get().refreshPreviewsForScope(scope);
    useAppStore.getState().showSuccess(
      `${t("success")}: ${summary.updated.toLocaleString()} / ${summary.scanned.toLocaleString()} (${t("skipped")}: ${summary.skipped.toLocaleString()})`
    );
    return summary;
  } catch (error) {
    useAppStore.getState().showError(readableError(error));
    throw error;
  }
}

export async function executeSelected(
  { get, set }: OperationQueueControllerContext,
  confirmed: boolean
): Promise<OperationLog[]> {
  const t = makeTranslator(useAppStore.getState().language);
  if (!confirmed || get().activeOperationKind) return [];
  const { displayPreviews, selectedOperationIds, executionIntent, previewRequestId } = get();
  let { operations } = resolveExecutableSelectedPreviews(
    displayPreviews,
    selectedOperationIds,
    executionIntent
  );
  if (!operations.length) return [];

  const materializationTargets = operations.filter(requiresExplicitMaterialization);

  const owner = materializationTargets.length ? crypto.randomUUID() : Symbol("execute");
  const canceled = () => get().operationOwner !== owner || get().isOperationCanceling;
  set({
    operationOwner: owner, activeOperationKind: materializationTargets.length ? "materialize" : "execute",
    lastExecutionLogs: [],
    executionError: "",
    isOperationCanceling: false,
    operationProgress: {
      kind: materializationTargets.length ? "materialize" : "execute",
      batchId: "",
      processed: 0,
      total: materializationTargets.length || operations.length,
      currentPath: operations[0]?.source_path ?? ""
    }
  });

  try {
    const initialCanonicalById = new Map(get().previews.map((preview) => [preview.id, preview]));
    const nameOverrides = get().previewNameOverrides;
    const materializedFingerprints = new Map<string, string>();
    for (const [index, preview] of materializationTargets.entries()) {
      set({
        operationProgress: {
          kind: "materialize",
          batchId: preview.id,
          processed: index,
          total: materializationTargets.length,
          currentPath: preview.source_path
        }
      });
      if (canceled()) return [];
      const materialized = await tauriApi.materializeProviderPreview(preview, typeof owner === "string" ? owner : undefined);
      if (canceled()) return [];
      if (materialized.previewId !== preview.id || materialized.fileId !== preview.fileId) {
        throw new Error("The authoritative preview changed during materialization; refresh it before executing.");
      }
      const nextFingerprint = materialized.nextOperationFingerprint;
      if (!nextFingerprint) {
        throw new Error("The authoritative preview did not return a post-materialization fingerprint.");
      }
      materializedFingerprints.set(preview.id, nextFingerprint);
    }
    if (materializationTargets.length) {
      const previewScope = get().previewScope;
      const previewSelection = get().previewSelection;
      let freshPreviews: OperationPreview[];
      if (previewScope) {
        if (previewSelection) {
          await get().refreshPreviewsForSelection(previewScope, previewSelection);
        } else {
          await get().refreshPreviewsForScope(previewScope);
        }
        freshPreviews = get().previews;
      } else {
        freshPreviews = await tauriApi.getOperationPreviewsByFileIds(
          operations.map((operation) => operation.fileId)
        );
      }

      if (canceled()) return [];
      const freshById = new Map(freshPreviews.map((preview) => [preview.id, preview]));
      for (const original of operations) {
        const fresh = freshById.get(original.id);
        const baseline = initialCanonicalById.get(original.id) ?? original;
        if (!fresh
          || fresh.fileId !== baseline.fileId
          || fresh.source_path !== baseline.source_path
          || fresh.target_path !== baseline.target_path
          || fresh.operation_type !== baseline.operation_type
          || fresh.conflict_policy !== baseline.conflict_policy
          || fresh.providerIdentityFingerprint !== baseline.providerIdentityFingerprint
          || (materializedFingerprints.has(original.id)
            && fresh.operationFingerprint !== materializedFingerprints.get(original.id))) {
          throw new Error("The authoritative preview changed during materialization; refresh it before executing.");
        }
      }

      const freshDisplayPreviews = freshPreviews.map((preview) =>
        applyPreviewNameOverride(preview, nameOverrides[preview.id])
      );
      const refreshedSelection = resolveExecutableSelectedPreviews(
        freshDisplayPreviews,
        selectedOperationIds,
        executionIntent
      );
      const originalIds = new Set(operations.map((operation) => operation.id));
      const refreshedIds = new Set(refreshedSelection.operations.map((operation) => operation.id));
      if (refreshedSelection.operations.length !== operations.length
        || [...originalIds].some((id) => !refreshedIds.has(id))) {
        throw new Error("The authoritative preview is no longer executable; refresh it before executing.");
      }
      operations = refreshedSelection.operations;
      if (previewScope) {
        const validOverrides = Object.fromEntries(
          Object.entries(nameOverrides).filter(([id]) => freshById.has(id))
        );
        set({
          previewNameOverrides: validOverrides,
          displayPreviews: freshDisplayPreviews
        });
      }
      set({
        activeOperationKind: "execute",
        operationProgress: {
          kind: "execute",
          batchId: "",
          processed: 0,
          total: operations.length,
          currentPath: operations[0]?.source_path ?? ""
        }
      });
    }
    if (canceled()) return [];
    const result = typeof owner === "string"
      ? await tauriApi.executeMoves(operations as OperationPreview[], owner)
      : await tauriApi.executeMoves(operations as OperationPreview[]);
    if (get().operationOwner !== owner) return result.logs;
    set((state) => ({
      operationLogs: mergeOperationLogs(result.logs, [...result.logs, ...state.operationLogs]).slice(0, MAX_OPERATION_LOGS),
      lastExecutionLogs: result.logs,
      selectedOperationIds: state.previewRequestId === previewRequestId ? new Set() : state.selectedOperationIds
    }));
    // The journal has committed. A failed projection must not invite a repeat
    // execution or erase the authoritative result from the confirmation view.
    let refreshFailed = false;
    const refreshSafely = async (refresh: () => Promise<unknown>) => {
      try {
        await refresh();
      } catch {
        refreshFailed = true;
      }
    };
    for (const operation of operations.filter((item) => item.id.startsWith("op-manual-rename-") || item.id.startsWith("op-manual-move-"))) {
      const log = result.logs.find((item) => item.status === "success" && (item.operation_type === "rename" || item.operation_type === "move" || item.operation_type === "move_rename") && item.new_name === operation.new_name && sameJournalLibraryPath(item.source_path, operation.source_path));
      if (log) await refreshSafely(() => refreshRenamedSelection(operation.fileId, log.path_after));
    }
    await refreshSafely(() => refreshManagedViews());
    const { previewScope, previewSelection } = get();
    if (previewScope && get().operationOwner === owner && get().previewRequestId === previewRequestId) {
      await refreshSafely(() => previewSelection
        ? get().refreshPreviewsForSelection(previewScope, previewSelection)
        : get().refreshPreviewsForScope(previewScope));
    }
    if (get().operationOwner !== owner) return result.logs;
    const succeeded = result.logs.filter((log) => log.status === "success").length;
    const failed = result.logs.filter((log) => log.status === "failed").length;
    const skipped = result.logs.filter((log) => log.status === "skipped").length;
    const unresolved = result.logs.length === 0 || result.logs.length > failed + skipped + succeeded;
    if (failed > 0 || unresolved || refreshFailed) {
      const warnings = [
        failed > 0 && `${t("failed")}: ${failed.toLocaleString()}`,
        unresolved && t("fmTaskNeedsReview"),
        refreshFailed && t("fmRefreshFailed")
      ];
      useAppStore.getState().showError(warnings.filter(Boolean).join(" · "));
    } else if (succeeded === 0 && skipped > 0) {
      useAppStore.getState().showSuccess(t("operationCanceled"));
    } else {
      useAppStore.getState().showSuccess(
        `${t("success")}: ${succeeded.toLocaleString()}${skipped ? ` (${t("skipped")}: ${skipped.toLocaleString()})` : ""}`
      );
    }
    return result.logs;
  } catch (error) {
    if (get().operationOwner !== owner) return [];
    const stale = isAuthoritativePreviewStale(error);
    if (stale) {
      if (get().previewRequestId !== previewRequestId) return [];
      if (operations.some((operation) => operation.id.startsWith("op-manual-rename-") || operation.id.startsWith("op-manual-move-"))) {
        set({ selectedOperationIds: new Set() });
      }
      // A stale batch is fail-closed: reacquire only the current authoritative
      // previews and leave the next execution to a new explicit user action.
      const requestId = previewRequestId + 1;
      set({ previewRequestId: requestId });
      const current = await reacquireStaleOperationPreviews({ get, set }, operations, requestId)
        .catch(() => get().previewRequestId === requestId);
      if (!current || get().operationOwner !== owner) return [];
    }
    const message = stale ? t("organizePreviewInvalidated") : localizedStableError(error, t);
    set({ executionError: message });
    useAppStore.getState().showError(message);
    return [];
  } finally {
    if (get().operationOwner === owner) set({
      operationOwner: null, activeOperationKind: null,
      isOperationCanceling: false,
      operationProgress: null
    });
  }
}

export type { PreviewExecutionIntent };
