import { useEffect, useRef, useState } from "react";
import { type TransferAction } from "../../../api/fileManagementApi";
import type { OperationLog } from "../../../types/domain";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import { formatCount } from "../../../i18n";
import { isSystemTrashOperation, operationTypeLabel, type OperationHistoryBatch } from "../../history/historyModel";
import { buttonGhost, buttonSecondary } from "../../../utils/tw";
import { formatBytes } from "../../../utils/format";
import { displayPathWithoutNamespace, localizedStableError } from "../../../utils/viewHelpers";
import { ScheduledTransfers } from "./ScheduledTransfers";
import { TransferQueue } from "./TransferQueue";
import { type ManagementPane } from "./useManagementPane";
import type { useTransferReview } from "./useTransferReview";

const taskActionKeys = {
  copy: "fmCopy", move: "fmMove", duplicate: "fmDuplicate", rename: "fmRename",
  trash: "fmSafeDelete", system_trash: "fmSystemDelete",
  create_directory: "fmNewFolder", create_file: "fmNewFile",
} as const satisfies Record<TransferAction, string>;

export function taskBatchStatus(batch: OperationHistoryBatch, live: boolean) {
  if (batch.logs.some((log) => log.status === "manual_review")) return "fmTaskNeedsReview";
  if (batch.pending > 0) return live ? "fmTaskActive" : "fmTaskNeedsReview";
  if ((batch.failed > 0 || batch.skipped > 0) && batch.success > 0) return "fmTaskPartial";
  if (batch.failed > 0) return "fmTaskFailed";
  if (batch.skipped > 0 && batch.success === 0) return "fmTaskSkipped";
  if (batch.success > 0) return "fmTaskCompleted";
  return "fmTaskNeedsReview";
}
export function copyCheckpoint(log: OperationLog) {
  const proof = log.target_full_hash;
  if (log.status !== "manual_review" || log.operation_type !== "copy" || !proof?.startsWith("copy-range-v1:")) return 0;
  try {
    const { offset, size } = JSON.parse(proof.slice("copy-range-v1:".length));
    return Number.isSafeInteger(offset) && offset > 0 && offset < size ? Number(offset) : 0;
  } catch { return 0; }
}
export function canRetryOperation(log: OperationLog) {
  return log.status === "failed" && log.operation_phase === "rolled_back"
    && (log.operation_type === "copy" || log.operation_type === "move" || log.operation_type === "duplicate")
    && Boolean(log.path_before && log.path_after);
}
function formatTransferEta(seconds: number) {
  const total = Math.max(0, Math.ceil(seconds));
  if (total < 60) return `${total}s`;
  if (total < 3600) return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
  return `${Math.floor(total / 3600)}:${String(Math.floor(total / 60) % 60).padStart(2, "0")}:${String(total % 60).padStart(2, "0")}`;
}

export function useTaskProgress(ctx: ManagementPane, transfer: ReturnType<typeof useTransferReview>) {
  const {
    t, language, state, surface, busy, panel, operationProgress, activeOperationKind,
    operationCanceling, operationTaskBatches, run, capturedSelection,
  } = ctx;
  const { cancelRunningTransfer, dispatchQueued, retryFailedOperation } = transfer;
  const taskAttentionCount = operationTaskBatches.reduce((count, batch) => count + batch.pending + batch.failed, 0)
    + operationTaskBatches.filter((batch) => batch.logs.some((log) => log.status === "manual_review")).length;
  const rawLiveTaskProgress = state.activeTransferTask?.phase === "execute" && activeOperationKind === "execute" ? operationProgress : null;
  // Only the outer operation index spans pages. The backend counts files
  // and bytes separately within the current operation.
  const liveTaskProgress = rawLiveTaskProgress && state.activeTransferTask?.totalItems != null && rawLiveTaskProgress.total > 0
    ? {
      ...rawLiveTaskProgress,
      processed: state.activeTransferTask.progressOffset + rawLiveTaskProgress.processed,
      total: state.activeTransferTask.totalItems
    }
    : rawLiveTaskProgress;
  const currentTransferLabel = displayPathWithoutNamespace(liveTaskProgress?.currentPath ?? "");
  const liveArchiveProgress = !state.activeTransferTask && activeOperationKind === "execute"
    && (operationProgress?.phase === "preparing" || operationProgress?.phase === "compressing" || operationProgress?.phase === "extracting")
    ? operationProgress
    : null;
  const [transferRate, setTransferRate] = useState<number | null>(null);
  const rateSample = useRef<{ batchId: string; at: number; bytes: number; rate: number | null } | null>(null);
  useEffect(() => {
    const progress = liveTaskProgress;
    if (!progress || progress.phase !== "copying" || progress.processedBytes === undefined || progress.totalBytes === undefined || progress.totalBytes <= progress.processedBytes) {
      rateSample.current = null;
      setTransferRate(null);
      return;
    }
    const at = performance.now();
    const previous = rateSample.current;
    if (previous?.batchId === progress.batchId && progress.processedBytes < previous.bytes) {
      rateSample.current = { batchId: progress.batchId, at, bytes: progress.processedBytes, rate: null };
      setTransferRate(null);
    } else if (previous?.batchId === progress.batchId && at - previous.at >= 350) {
      const instantRate = (progress.processedBytes - previous.bytes) / ((at - previous.at) / 1000);
      const rate = instantRate > 0 ? previous.rate === null ? instantRate : previous.rate * 0.65 + instantRate * 0.35 : null;
      rateSample.current = { batchId: progress.batchId, at, bytes: progress.processedBytes, rate };
      setTransferRate(rate);
    } else if (previous?.batchId !== progress.batchId) {
      rateSample.current = { batchId: progress.batchId, at, bytes: progress.processedBytes, rate: null };
      setTransferRate(null);
    }
    const stallTimeout = window.setTimeout(() => {
      rateSample.current = null;
      setTransferRate(null);
    }, 1500);
    return () => window.clearTimeout(stallTimeout);
  }, [liveTaskProgress?.batchId, liveTaskProgress?.phase, liveTaskProgress?.processedItems, liveTaskProgress?.processedBytes, liveTaskProgress?.totalBytes, liveTaskProgress?.totalItems]);
  const taskOperationStatus = (log: OperationLog, live: boolean) => log.status === "success" ? t("fmTaskCompleted")
    : log.status === "skipped" ? t("fmTaskSkipped")
      : log.status === "manual_review" || log.status === "pending" && !live ? t("fmTaskNeedsReview")
        : log.status === "pending" ? t("fmTaskActive") : t("fmTaskFailed");
  const taskPhaseLabel = (phase?: string) => {
    const keys: Record<string, string> = {
      prepared: "fmTaskPhasePrepared", source_claimed: "fmTaskPhaseSourceClaimed", copying: "fmTaskPhaseCopying",
      cloning: "fmTaskPhaseCloning",
      compressing: "fmTaskPhaseCompressing", extracting: "fmTaskPhaseExtracting",
      target_committed: "fmTaskPhaseTargetCommitted", source_cleanup_pending: "fmTaskPhaseCleanupPending",
      preparing: "fmTaskPhasePreparing", verify_source: "fmTaskPhaseVerifying",
      verify_staging: "fmTaskPhaseVerifying", verify_target: "fmTaskPhaseVerifying",
      publishing: "fmTaskPhasePublishing", source_retirement: "fmTaskPhaseSourceRetirement",
      manual_review: "fmTaskNeedsReview", rolled_back: "fmTaskPhaseRolledBack", completed: "fmTaskCompleted"
    };
    const key = (keys[phase ?? ""] ?? "fmTaskPhaseUnknown") as Parameters<typeof t>[0];
    return t(key);
  };
  const taskProgressDetails = (progress: typeof liveTaskProgress, archive = false) => {
    if (!progress) return "";
    const parts: string[] = [];
    // Archive progress uses processed/total for bytes, not selected items.
    if (!archive && progress.total > 0) {
      parts.push(`${progress.processed}/${progress.total} ${t("fmTaskItems")}`);
    }
    if (progress.processedItems !== undefined) {
      parts.push(progress.totalItems === undefined
        ? progress.processedItems + " " + t("fmTaskFiles")
        : progress.processedItems + "/" + progress.totalItems + " " + t("fmTaskFiles"));
    }
    if (progress.processedBytes !== undefined) {
      parts.push(progress.totalBytes === undefined
        ? formatBytes(progress.processedBytes) + " " + t("fmTaskBytesTransferred")
        : formatBytes(progress.processedBytes) + " / " + formatBytes(progress.totalBytes));
      if (progress.phase === "copying" && progress.totalBytes !== undefined && progress.processedBytes < progress.totalBytes) {
        if (transferRate !== null && transferRate > 0) {
          parts.push(`${t("fmTaskSpeed")}: ${formatBytes(transferRate)}/s`);
          parts.push(`${t("fmTaskEta")}: ${formatTransferEta((progress.totalBytes - progress.processedBytes) / transferRate)}`);
        } else {
          parts.push(`${t("fmTaskEta")}: ${t("fmTaskEtaComputing")}`);
        }
      }
    } else {
      parts.push(t("fmTaskBytesUnknown"));
    }
    return parts.join(" · ");
  };
  const taskProgressBar = (progress: typeof liveTaskProgress) => {
    const label = progress?.phase ? taskPhaseLabel(progress.phase) : t("fmExecuting");
    const meter = (done: number, total: number) => {
      const value = Math.max(0, Math.min(done, total));
      return <div className="fm-progress-meter">
        <progress aria-label={label} max={total} value={value}/>
        <span aria-hidden="true">{Math.floor(value / total * 100)}%</span>
      </div>;
    };
    if (progress?.processedBytes !== undefined && progress.totalBytes !== undefined && progress.totalBytes > 0) {
      return meter(progress.processedBytes, progress.totalBytes);
    }
    if (progress?.processedItems !== undefined && progress.totalItems !== undefined && progress.totalItems > 0) {
      return meter(progress.processedItems, progress.totalItems);
    }
    if (progress && !progress.phase && progress.total > 0) return meter(progress.processed, progress.total);
    return <progress aria-label={label}/>;
  };
  const archiveDetails = liveArchiveProgress && <>
      <div className="fm-task-heading"><strong>{taskPhaseLabel(liveArchiveProgress.phase)}</strong><button className={buttonGhost} disabled={operationCanceling} onClick={() => void useOperationQueueStore.getState().cancelOperations()}>{operationCanceling ? t("fmCancelPending") : t("fmCancelRunning")}</button></div>
      {taskProgressBar(liveArchiveProgress)}
      <span className="fm-path" title={displayPathWithoutNamespace(liveArchiveProgress.currentPath ?? "")}>{displayPathWithoutNamespace(liveArchiveProgress.currentPath ?? "")}</span>
      <p className="fm-muted">{taskProgressDetails(liveArchiveProgress, true)}</p>
    </>;

  const dialogs = <>
      {panel === "tasks" && <>
        <p className="fm-muted">{t("fmTaskCenterDescription")}</p>
        {archiveDetails && <section className="fm-task-entry" aria-label={t("fmTaskActive")}>{archiveDetails}</section>}
        {state.activeTransferTask && <section className="fm-task-entry" aria-label={t("fmTaskActive")}>
          <div className="fm-task-heading"><strong>{t(state.activeTransferTask.phase === "awaiting_conflict" ? "fmTaskAwaitingConflict" : state.activeTransferTask.cancelRequested ? "fmCancelPending" : state.activeTransferTask.phase === "execute" ? "fmExecuting" : "fmPreparing")}</strong>
            {state.activeTransferTask.totalItems !== null && <span>{state.activeTransferTask.totalItems} {t("fmTaskItems")}</span>}
          </div>
          <p>{t(taskActionKeys[state.activeTransferTask.action])}</p>
          <p className="fm-path" title={state.activeTransferTask.sourceSummary}>{t("fmSource")}: {state.activeTransferTask.sourceSummary || "—"}</p>
          <p className="fm-path" title={state.activeTransferTask.destinationSummary}>{t("fmDestination")}: {state.activeTransferTask.destinationSummary || "—"}</p>
          {liveTaskProgress && taskProgressBar(liveTaskProgress)}
          {liveTaskProgress && <p>{`${liveTaskProgress.phase ? taskPhaseLabel(liveTaskProgress.phase) : `${liveTaskProgress.processed}/${liveTaskProgress.total}`} · ${currentTransferLabel}`}</p>}
          <p className="fm-muted">{taskProgressDetails(liveTaskProgress) || t("fmTaskBytesUnknown")}</p>
          {state.transferOpen && <p role="status">{t("fmTaskAwaitingConflict")}</p>}
          {state.transferRunning && <button className={buttonSecondary} disabled={state.activeTransferTask.cancelRequested} onClick={cancelRunningTransfer}>{state.activeTransferTask.cancelRequested ? t("fmCancelPending") : t("fmCancelRunning")}</button>}
        </section>}
        <ScheduledTransfers foreground={state.activeTransferTask?.executionId} pending={state.backgroundCount}/>
        <TransferQueue selectionCount={surface?.count ?? 0} destination={surface?.browse ? surface.routingHint : undefined}
          busy={busy || state.transferOpen || state.backgroundCount >= 4} capture={capturedSelection} run={run} dispatch={dispatchQueued} />
        {!operationTaskBatches.length && !liveArchiveProgress && !state.activeTransferTask && !state.backgroundCount && !state.transferReview.length && !state.queuedTickets.length && <p className="fm-empty">{t("fmTaskNoHistory")}</p>}
        <ul className="fm-task-list">{operationTaskBatches.map((batch) => {
          const live = activeOperationKind === "execute" && operationProgress?.batchId === batch.id;
          const firstOperation = batch.logs[0];
          const operationLabel = firstOperation && isSystemTrashOperation(firstOperation)
            ? t("fmSystemDelete")
            : firstOperation?.operation_type === "move_to_trash"
              ? t("fmSafeDelete")
              : firstOperation ? operationTypeLabel(firstOperation, t) : t("historyOperationSourceUnknown");
          const status = taskBatchStatus(batch, live);
          const firstName = firstOperation?.name_after || firstOperation?.name_before;
          return <li key={batch.id} className="fm-task-entry" data-task-status={status}>
            <div className="fm-task-heading">
              <strong>{t(status)}</strong>
              <span>{formatCount(t, batch.total, { zero: "historyBatchItemsZero", one: "historyBatchItemsOne", other: "historyBatchItemsOther" })}</span>
            </div>
            <p className="fm-path" title={displayPathWithoutNamespace(firstOperation?.source_path ?? "")}>{operationLabel}{firstName && ` · ${firstName}`}</p>
            <details><summary>{t("fmTaskCompleted")} {batch.success}/{batch.total}{batch.failed > 0 && ` · ${t("fmTaskFailed")} ${batch.failed}`}{batch.skipped > 0 && ` · ${t("fmTaskSkipped")} ${batch.skipped}`}</summary>
              <ul className="fm-task-items">{batch.logs.map((log) => <li key={log.id}>
                <div className="fm-task-heading"><strong>{log.name_after || log.name_before}</strong><span>{taskOperationStatus(log, live)}</span></div>
                <p className="fm-path" title={displayPathWithoutNamespace(log.path_before)}>{t("fmSource")}: {displayPathWithoutNamespace(log.path_before)}</p>
                <p className="fm-path" title={displayPathWithoutNamespace(log.path_after)}>{t("fmDestination")}: {displayPathWithoutNamespace(log.path_after)}</p>
                <p className="fm-muted">{taskPhaseLabel(log.operation_phase)}</p>
                {log.error_message && <p role="alert" className="fm-item-error">{localizedStableError(log.error_message, t)}</p>}
                {copyCheckpoint(log) > 0 && <>
                  <p className="fm-muted">{language === "zh"
                    ? `已持久化 ${Math.floor(copyCheckpoint(log) / 1048576)} MiB。继续前会核验来源、目录和暂存内容。重新开始会保留旧暂存文件。`
                    : `${Math.floor(copyCheckpoint(log) / 1048576)} MiB saved. Resume verifies the source, folder and staged bytes. Restart preserves the old staging file.`}</p>
                  <button className={buttonSecondary} disabled={busy || state.transferActive} onClick={() => void retryFailedOperation(log, false)}>{language === "zh" ? "核验并继续复制" : "Verify and resume copy"}</button>
                  <button className={buttonSecondary} disabled={busy || state.transferActive} onClick={() => void retryFailedOperation(log, true)}>{language === "zh" ? "从头重新复制" : "Restart copy"}</button>
                </>}
                {canRetryOperation(log) && <button className={buttonSecondary} disabled={busy || state.transferActive} onClick={() => void retryFailedOperation(log)}>{t("fmRetrySafe")}</button>}
              </li>)}</ul>
            </details>
          </li>;
        })}</ul>
      </>}
  </>;
  return {
    taskAttentionCount, liveTaskProgress, taskPhaseLabel, taskProgressBar, currentTransferLabel,
    taskProgressDetails, liveArchiveProgress, archiveDetails, taskOperationStatus, dialogs,
  };
}
