import { invokeCommand, listenTo, type EventHandler } from "./core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type {
  ExecuteOperationRequest,
  ExecuteOperationResult,
  FileLibraryFilters,
  LibraryScope,
  LibrarySelectionV1,
  OperationLog,
  OperationLogBatch,
  OperationPreview,
  OperationPreviewResult,
  RecoveryAction,
  RecoveryActionResult,
  RestoreMovesResult
} from "../types/domain";
import { rejectUnavailableFileMutation } from "../utils/fileMutationCapability";
import { isPosixAbsolutePath } from "../utils/viewHelpers";
import type { OperationProgressPayload } from "./types";

/** A backend-published target supplies a destination intent, never an executable path. */
export function manualMoveDestinationDirectory(operation: Pick<OperationPreview, "target_path">): string {
  const target = operation.target_path;
  const path = isPosixAbsolutePath(target) ? target : target.replace(/\\/g, "/");
  const slash = path.lastIndexOf("/");
  if (slash < 0) throw new Error("operation_preview_stale");
  const parent = path.slice(0, slash);
  return slash === 0 || /^(?:\/\/\?\/)?[a-z]:$/i.test(parent) ? parent + "/" : parent;
}

export const operationApi = {
  executeMoves(operations: OperationPreview[], operationOwner?: string): Promise<ExecuteOperationResult> {
    const unavailable = rejectUnavailableFileMutation<ExecuteOperationResult>();
    if (unavailable) return unavailable;
    const operationFingerprints = operations.map((operation) => operation.operationFingerprint?.trim() ?? "");
    if (operationFingerprints.some((fingerprint) => !fingerprint)) {
      return Promise.reject(new Error("operation_preview_stale"));
    }
    const request: ExecuteOperationRequest = {
      operations: operations.map((operation, index) => ({
        id: operation.id,
        fileId: operation.fileId,
        operationFingerprint: operationFingerprints[index],
        expectedRevision: operationFingerprints[index],
        ...(operation.new_name !== operation.old_name || operation.id.startsWith("op-manual-move-") ? { newName: operation.new_name } : {}),
        ...(operation.id.startsWith("op-manual-move-") ? { destinationDirectory: manualMoveDestinationDirectory(operation) } : {})
      }))
    };
    return invokeCommand<ExecuteOperationResult>("execute_moves", { request, ...(operationOwner ? { operationOwner } : {}) });
  },
  restoreMoves(logs: OperationLog[]): Promise<RestoreMovesResult> {
    const unavailable = rejectUnavailableFileMutation<RestoreMovesResult>();
    if (unavailable) return unavailable;
    return invokeCommand<RestoreMovesResult>("restore_moves", { request: { logIds: logs.map((log) => log.id) } });
  },
  resolveOperationRecovery(logId: string, action: RecoveryAction, targetPath?: string): Promise<RecoveryActionResult> {
    const unavailable = rejectUnavailableFileMutation<RecoveryActionResult>();
    if (unavailable) return unavailable;
    return invokeCommand<RecoveryActionResult>("resolve_operation_recovery", {
      request: {
        logId,
        action,
        targetPath: targetPath ?? null
      }
    });
  },
  cancelOperations(operationOwner?: string): Promise<void> {
    return operationOwner ? invokeCommand<void>("cancel_operations", { operationOwner }) : invokeCommand<void>("cancel_operations");
  },
  materializeProviderPreview(preview: OperationPreview, operationOwner?: string): Promise<{
    previewId: string;
    fileId: string;
    materialization: string;
    nextOperationFingerprint: string | null;
  }> {
    const unavailable = rejectUnavailableFileMutation<{
      previewId: string;
      fileId: string;
      materialization: string;
      nextOperationFingerprint: string | null;
    }>();
    if (unavailable) return unavailable;
    const operationFingerprint = preview.operationFingerprint;
    if (!operationFingerprint) {
      return Promise.reject(new Error("This preview must be refreshed before materialization."));
    }
    return invokeCommand("materialize_provider_preview", {
      ...(operationOwner ? { operationOwner } : {}),
      request: {
        previewId: preview.id,
        fileId: preview.fileId,
        operationFingerprint,
        expectedRevision: operationFingerprint
      }
    });
  },
  getOperationLogs(limit = 500): Promise<OperationLog[]> {
    return invokeCommand<OperationLog[]>("get_operation_logs", { limit });
  },
  getOperationBatch(batchId: string): Promise<OperationLogBatch | null> {
    return invokeCommand<OperationLogBatch | null>("get_operation_batch", { batchId });
  },
  getLatestOperationBatch(): Promise<OperationLogBatch | null> {
    return invokeCommand<OperationLogBatch | null>("get_latest_operation_batch");
  },
  getOperationLogsByIds(ids: string[]): Promise<OperationLog[]> {
    return invokeCommand<OperationLog[]>("get_operation_logs_by_ids", { ids });
  },
  getOperationPreviewsForScope(scope: LibraryScope, filters?: FileLibraryFilters, limit?: number, offset?: number): Promise<OperationPreviewResult> {
    return invokeCommand<OperationPreviewResult>("get_operation_previews_for_scope", {
      scope,
      filter: filters ?? null,
      limit,
      offset
    });
  },
  getOperationPreviewsByFileIds(fileIds: string[]): Promise<OperationPreview[]> {
    return invokeCommand<OperationPreview[]>("get_operation_previews_by_file_ids", { fileIds });
  },
  getManualMoveOperationPreview(fileId: string, destinationDirectory: string, newName: string): Promise<OperationPreview> {
    return invokeCommand<OperationPreview>("get_manual_move_operation_preview", { fileId, destinationDirectory, newName });
  },
  getManualRenameOperationPreview(fileId: string, newName: string): Promise<OperationPreview> {
    return invokeCommand<OperationPreview>("get_manual_rename_operation_preview", { fileId, newName });
  },
  getManualRenameOperationPreviews(rows: { fileId: string; name: string }[]): Promise<({ Ok: OperationPreview } | { Err: string })[]> {
    return invokeCommand("get_manual_rename_operation_previews", { rows: rows.map(row => [row.fileId, row.name]) });
  },
  getPermanentDeleteOperationPreview(fileId: string): Promise<OperationPreview> {
    return invokeCommand<OperationPreview>("get_permanent_delete_operation_preview", { fileId });
  },
  getOperationPreviewsForSelection(selection: LibrarySelectionV1, limit?: number, offset?: number): Promise<OperationPreviewResult> {
    return invokeCommand<OperationPreviewResult>("get_operation_previews_for_selection", { selection, limit, offset });
  },
  revealInFolder(path: string): Promise<void> {
    return invokeCommand<void>("reveal_in_folder", { path });
  },
  onOperationProgress(handler: EventHandler<OperationProgressPayload>): Promise<UnlistenFn> {
    return listenTo("operation-progress", handler);
  }
};
