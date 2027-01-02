import { create } from "zustand";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { tauriApi, type OperationProgressPayload } from "../api/tauriApi";
import { makeTranslator } from "../i18n";
import type {
  CleanupRestoreProgressPayload,
  CleanupRestoreResult,
  CleanupTrashItem,
  LibraryScope,
  LibrarySelectionV1,
  OperationLog,
  OperationPreview,
  OperationPreviewResult,
  RuleExecutionSummary
} from "../types/domain";
import { applyPreviewNameOverride, localId, readableError } from "../utils/viewHelpers";
import { useAppStore } from "./useAppStore";
import { organizeScopeKey, validateOrganizeFileName } from "../views/organize/organizeModel";
import {
  type RestoreExecutionIntent,
  type RestoreResultSummary
} from "../views/history/historyModel";
import {
  isPreviewExecutable,
  MAX_OPERATION_LOGS,
  distinctPreviews, mergeOperationLogs,
  type PreviewExecutionIntent
} from "./operationQueue/selectors";
import {
  cancelCleanupRestore,
  confirmCleanupRestore,
  prepareCleanupRestoreIntent
} from "./operationQueue/cleanupRestoreController";
import { executeSelected, runDispatch } from "./operationQueue/operationExecutionController";
import { cancelOperations, initializeOperationQueue, releaseOperationListeners } from "./operationQueue/operationProgressController";
import {
  confirmOperationRestore,
  prepareOperationRestoreIntent
} from "./operationQueue/operationRestoreController";
export {
  isPreviewBackendApproved,
  isPreviewExecutable,
  MAX_OPERATION_LOGS,
  mergeOperationLogs,
  operationConfirmationTone,
  operationNeedsCleanupConfirmation,
  previewsForExecutionIntent,
  resolveExecutableSelectedPreviews,
  resolvePreviewEligibility,
  selectionForPreviewGroup
} from "./operationQueue/selectors";
export type {
  ExecutablePreviewSelection,
  OperationConfirmationTone,
  PreviewEligibility,
  PreviewExecutionIntent,
  PreviewExclusionReason
} from "./operationQueue/selectors";

export const MAX_LOGS = MAX_OPERATION_LOGS;

export type RestoreConfirmationOutcome<T> =
  | { status: "executed"; value: T }
  | { status: "stale"; intent: RestoreExecutionIntent }
  | { status: "rejected"; message: string };

export interface OperationQueueStore {
  operationLogs: OperationLog[];
  historyRequestId: number;
  selectedOperationIds: Set<string>;
  previewNameOverrides: Record<string, string>;
  previews: OperationPreview[];
  displayPreviews: OperationPreview[];
  previewScope: LibraryScope | null;
  previewSelection: LibrarySelectionV1 | null;
  previewTotal: number;
  previewLimit: number;
  previewNextOffset: number;
  previewTruncated: boolean;
  previewHasMore: boolean;
  previewActionCount: number;
  lastExecutionLogs: OperationLog[];
  lastRestoreResult: OperationLog[];
  lastRestoreSummary: RestoreResultSummary | null;
  cleanupRestoreResult: CleanupRestoreResult | null;
  cleanupRestoreProgress: CleanupRestoreProgressPayload | null;
  cleanupRestoreJobId: string | null;
  cleanupRestoreError: string;
  restoreTechnicalError: string;
  restoreError: string;
  restoreIntent: RestoreExecutionIntent | null;
  restorePreparationId: string | null;
  executionIntent: PreviewExecutionIntent;
  executionError: string;
  previewRequestId: number;
  requestedHistoryBatchId: string | null;
  requestedCleanupBatchId: string | null;
  operationProgress: OperationProgressPayload | null;
  isOperationCanceling: boolean;
  operationOwner: symbol | string | null;
  activeOperationKind: OperationProgressPayload["kind"] | null;
  listenersRegistered: boolean;
  registrationPromise: Promise<void> | null;
  unlistener?: UnlistenFn;
  initializeOperationQueue: () => Promise<void>;
  releaseOperationListeners: () => void;
  loadPersistedOperationLogs: () => Promise<void>;
  refreshOperationLogs: () => Promise<OperationLog[]>;
  setPreviewResult: (result: OperationPreviewResult, scope: LibraryScope, selection?: LibrarySelectionV1 | null) => void;
  refreshPreviewsForScope: (scope: LibraryScope) => Promise<OperationPreviewResult>;
  refreshPreviewsForFiles: (scope: LibraryScope, fileIds: Set<string>) => Promise<OperationPreviewResult | null>;
  refreshPreviewsForSelection: (scope: LibraryScope, selection: LibrarySelectionV1) => Promise<OperationPreviewResult>;
  loadMorePreviews: () => Promise<void>;
  setSelectedOperationIds: (ids: Set<string>) => void;
  startOrganizePreviewSession: (scopeKey: string, allowedPreviewIds: Set<string>) => void;
  clearExecutionIntent: () => void;
  runDispatch: (confirmed: boolean) => Promise<RuleExecutionSummary>;
  executeSelected: (confirmed: boolean) => Promise<OperationLog[]>;
  prepareOperationRestoreIntent: (selectedIds: ReadonlySet<string> | readonly string[]) => Promise<RestoreExecutionIntent | null>;
  prepareCleanupRestoreIntent: (items: readonly CleanupTrashItem[]) => Promise<RestoreExecutionIntent | null>;
  confirmOperationRestore: (sessionId: string) => Promise<RestoreConfirmationOutcome<OperationLog[]>>;
  confirmCleanupRestore: (sessionId: string) => Promise<RestoreConfirmationOutcome<CleanupRestoreResult>>;
  invalidateRestoreIntent: () => void;
  cancelOperations: () => Promise<void>;
  materializePreview: (preview: OperationPreview) => Promise<void>;
  cancelCleanupRestore: () => Promise<void>;
  onRenamePreview: (id: string, name: string) => void;
}

function applyOverrides(
  previews: OperationPreview[],
  previewNameOverrides: Record<string, string>
) {
  return previews.map((preview) => {
    const override = previewNameOverrides[preview.id];
    if (override !== undefined && validateOrganizeFileName(override) !== null) return { ...preview, new_name: override };
    return applyPreviewNameOverride(preview, override);
  });
}

function previewActionCount(displayPreviews: OperationPreview[]) {
  return displayPreviews.filter((preview) => preview.status === "pending").length;
}

function defaultSelectedPreviewIds(previews: OperationPreview[]) {
  return new Set(
    previews
      .filter((preview) => preview.selected_by_default && isPreviewExecutable(preview))
      .map((preview) => preview.id)
  );
}

function reconcileExecutionIntent(intent: PreviewExecutionIntent, previews: OperationPreview[]) {
  if (intent?.source !== "organize") return intent;
  const valid = new Set(previews.map((preview) => preview.id));
  return { ...intent, allowedPreviewIds: new Set([...intent.allowedPreviewIds].filter((id) => valid.has(id))) };
}

export const useOperationQueueStore = create<OperationQueueStore>((set, get) => ({
  operationLogs: [],
  historyRequestId: 0,
  selectedOperationIds: new Set(),
  previewNameOverrides: {},
  previews: [],
  displayPreviews: [],
  previewScope: null,
  previewSelection: null,
  previewTotal: 0,
  previewLimit: 0,
  previewNextOffset: 0,
  previewTruncated: false,
  previewHasMore: false,
  previewActionCount: 0,
  lastExecutionLogs: [],
  lastRestoreResult: [],
  lastRestoreSummary: null,
  cleanupRestoreResult: null,
  cleanupRestoreProgress: null,
  cleanupRestoreJobId: null,
  cleanupRestoreError: "",
  restoreTechnicalError: "",
  restoreError: "",
  restoreIntent: null,
  restorePreparationId: null,
  executionIntent: null,
  executionError: "",
  previewRequestId: 0,
  requestedHistoryBatchId: null,
  requestedCleanupBatchId: null,
  operationProgress: null,
  isOperationCanceling: false,
  operationOwner: null,
  activeOperationKind: null,
  listenersRegistered: false,
  registrationPromise: null,
  initializeOperationQueue: () => initializeOperationQueue({ get, set }),
  releaseOperationListeners: () => releaseOperationListeners({ get, set }),
  loadPersistedOperationLogs: async () => {
    try {
      await get().refreshOperationLogs();
    } catch (error) {
      useAppStore.getState().showError(readableError(error));
    }
  },
  refreshOperationLogs: async () => {
    const requestId = get().historyRequestId + 1;
    const prior = get().operationLogs;
    set({ historyRequestId: requestId });
    const persistedLogs = await tauriApi.getOperationLogs(MAX_LOGS);
    if (get().historyRequestId !== requestId || get().operationLogs !== prior) return get().operationLogs;
    set((state) => ({ operationLogs: mergeOperationLogs(persistedLogs, state.operationLogs) }));
    return persistedLogs;
  },
  setPreviewResult: (result, scope, selection = null) => {
    const previews = distinctPreviews(result.previews);
    const displayPreviews = applyOverrides(previews, {});
    set((state) => {
      const scopedIntent = state.executionIntent?.source === "organize" && state.executionIntent.scopeKey !== organizeScopeKey(scope)
        ? null
        : state.executionIntent;
      const executionIntent = reconcileExecutionIntent(scopedIntent, previews);
      const allowed = executionIntent?.source === "organize" ? executionIntent.allowedPreviewIds : null;
      return {
        previewRequestId: state.previewRequestId + 1,
        previews,
        displayPreviews,
        previewNameOverrides: {},
        previewScope: scope,
        previewSelection: selection,
        previewTotal: result.total,
        previewLimit: result.limit,
        // The server offset counts rows consumed, including repeated IDs.
        previewNextOffset: result.offset + result.previews.length,
        previewTruncated: result.truncated,
        previewHasMore: result.hasMore,
        previewActionCount: previewActionCount(displayPreviews),
        executionIntent,
        selectedOperationIds: allowed
          ? new Set([...state.selectedOperationIds].filter((id) => allowed.has(id)))
          : defaultSelectedPreviewIds(previews)
      };
    });
  },
  refreshPreviewsForScope: async (scope) => {
    const requestId = get().previewRequestId + 1;
    set({ previewRequestId: requestId });
    const result = await tauriApi.getOperationPreviewsForScope(scope);
    if (get().previewRequestId !== requestId) return result;
    get().setPreviewResult(result, scope, null);
    return result;
  },
  refreshPreviewsForSelection: async (scope, selection) => {
    const requestId = get().previewRequestId + 1;
    set({ previewRequestId: requestId });
    const result = await tauriApi.getOperationPreviewsForSelection(selection);
    if (get().previewRequestId !== requestId) return result;
    get().setPreviewResult(result, scope, selection);
    return result;
  },
  refreshPreviewsForFiles: async (scope, fileIds) => {
    const requestId = get().previewRequestId + 1;
    set({
      previewRequestId: requestId,
      previews: [],
      displayPreviews: [],
      previewNameOverrides: {},
      previewTotal: 0,
      previewHasMore: false,
      previewTruncated: false
    });
    const requestedIds = [...fileIds].slice(0, 100_000);
    const previews = distinctPreviews(await tauriApi.getOperationPreviewsByFileIds(requestedIds));
    if (get().previewRequestId !== requestId) return null;
    const result: OperationPreviewResult = {
      previews,
      total: previews.length,
      limit: requestedIds.length,
      offset: 0,
      truncated: false,
      hasMore: false
    };
    get().setPreviewResult(result, scope, null);
    return result;
  },
  loadMorePreviews: async () => {
    const state = get();
    if (!state.previewScope || !state.previewHasMore) return;

    const limit = state.previewLimit || 1000;
    const offset = state.previewNextOffset;
    try {
      const result = state.previewSelection
        ? await tauriApi.getOperationPreviewsForSelection(state.previewSelection, limit, offset)
        : await tauriApi.getOperationPreviewsForScope(state.previewScope, undefined, limit, offset);
      set((current) => {
        if (current.previewRequestId !== state.previewRequestId || current.previews !== state.previews) return current;
        const seen = new Set(current.previews.map((preview) => preview.id));
        const appended = distinctPreviews(result.previews, seen);
        const previews = [...current.previews, ...appended];
        const selectedOperationIds = new Set(current.selectedOperationIds);
        for (const id of defaultSelectedPreviewIds(appended)) {
          selectedOperationIds.add(id);
        }
        const displayPreviews = applyOverrides(previews, current.previewNameOverrides);
        return {
          previews,
          displayPreviews,
          selectedOperationIds,
          previewTotal: result.total,
          previewLimit: result.limit,
          previewNextOffset: offset + result.previews.length,
          previewTruncated: result.truncated,
          previewHasMore: result.hasMore,
          previewActionCount: previewActionCount(displayPreviews)
        };
      });
    } catch (error) {
      if (get().previewRequestId !== state.previewRequestId || get().previews !== state.previews) return;
      useAppStore.getState().showError(readableError(error));
      throw error;
    }
  },
  setSelectedOperationIds: (ids) => set((state) => {
    const allowed = state.executionIntent?.source === "organize" ? state.executionIntent.allowedPreviewIds : null;
    return { selectedOperationIds: allowed ? new Set([...ids].filter((id) => allowed.has(id))) : ids };
  }),
  startOrganizePreviewSession: (scopeKey, allowedPreviewIds) => set({
    executionIntent: { source: "organize", scopeKey, allowedPreviewIds: new Set(allowedPreviewIds), initialAllowedCount: allowedPreviewIds.size, sessionId: localId("organize-preview") },
    selectedOperationIds: new Set(allowedPreviewIds),
    lastExecutionLogs: [],
    executionError: ""
  }),
  clearExecutionIntent: () => set({ executionIntent: null, selectedOperationIds: new Set(), lastExecutionLogs: [], executionError: "" }),
  runDispatch: (confirmed) => runDispatch({ get, set }, confirmed),
  executeSelected: (confirmed) => executeSelected({ get, set }, confirmed),
  prepareOperationRestoreIntent: (selectedIds) => prepareOperationRestoreIntent({ get, set }, selectedIds),
  prepareCleanupRestoreIntent: (items) => prepareCleanupRestoreIntent({ get, set }, items),
  confirmOperationRestore: (sessionId) => confirmOperationRestore({ get, set }, sessionId),
  confirmCleanupRestore: (sessionId) => confirmCleanupRestore({ get, set }, sessionId),
  invalidateRestoreIntent: () => set({ restoreIntent: null, restorePreparationId: null }),
  cancelOperations: () => cancelOperations({ get, set }),
  materializePreview: async (preview) => {
    if (get().activeOperationKind) {
      useAppStore.getState().showError(
        makeTranslator(useAppStore.getState().language)("operationAlreadyInProgress")
      );
      return;
    }
    const owner = crypto.randomUUID();
    set({
      operationOwner: owner, activeOperationKind: "materialize",
      isOperationCanceling: false,
      executionError: "",
      operationProgress: {
        kind: "materialize",
        batchId: preview.id,
        processed: 0,
        total: 1,
        currentPath: preview.source_path
      }
    });
    try {
      const materialized = await tauriApi.materializeProviderPreview(preview, owner);
      if (get().operationOwner !== owner || get().isOperationCanceling) return;
      if (materialized.previewId !== preview.id || materialized.fileId !== preview.fileId) {
        throw new Error("The authoritative preview changed during materialization; refresh it before executing.");
      }
      if (!materialized.nextOperationFingerprint) {
        throw new Error("The authoritative preview did not return a post-materialization fingerprint.");
      }
      set({
        operationProgress: {
          kind: "materialize",
          batchId: preview.id,
          processed: 1,
          total: 1,
          currentPath: preview.source_path
        }
      });
      const state = get();
      if (state.previewScope) {
        if (state.previewSelection) {
          await state.refreshPreviewsForSelection(state.previewScope, state.previewSelection);
        } else {
          await state.refreshPreviewsForScope(state.previewScope);
        }
      }
    } catch (error) {
      if (get().operationOwner !== owner) return;
      const message = readableError(error);
      set({ executionError: message });
      useAppStore.getState().showError(message);
    } finally {
      if (get().operationOwner === owner) set({
        operationOwner: null, activeOperationKind: null,
        isOperationCanceling: false,
        operationProgress: null
      });
    }
  },
  cancelCleanupRestore: () => cancelCleanupRestore({ get, set }),
  onRenamePreview: (id, name) => {
    if (get().previewNameOverrides[id] === name) return;
    set((state) => {
      const preview = state.previews.find((item) => item.id === id);
      if (!preview) return {};
      const previewNameOverrides = { ...state.previewNameOverrides, [id]: name };
      const displayPreviews = applyOverrides(state.previews, previewNameOverrides);
      return {
        previewNameOverrides,
        displayPreviews,
        previewActionCount: previewActionCount(displayPreviews)
      };
    });
  }
}));
