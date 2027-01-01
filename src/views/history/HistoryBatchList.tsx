import { useRef, type RefObject } from "react";
import { AlertCircle, Check, ChevronRight, Circle, CircleOff, FolderInput, LoaderCircle, MinusCircle, RotateCcw, Trash2 } from "lucide-react";
import type { Translator } from "../../types/ui";
import type { OperationLog } from "../../types/domain";
import { formatCount } from "../../i18n";
import { cn, selectedFocusSurface } from "../../utils/tw";
import { compactPath, formatDisplayPath, displayPathWithoutNamespace } from "../../utils/viewHelpers";
import { historyTime, isNoOpLog, operationTypeLabel, type OperationHistoryBatch } from "./historyModel";

function executionStateLabel(batch: OperationHistoryBatch, t: Translator) {
  if (batch.executionState === "manual_review") return t("historyStatusManualReview");
  if (batch.executionState === "partial") return t("historyStatusPartial");
  if (batch.executionState === "failed") return t("historyStatusFailed");
  if (batch.executionState === "skipped") return t("historyStatusSkipped");
  if (batch.executionState === "canceled") return t("historyStatusCanceled");
  if (batch.executionState === "pending") return t("historyStatusPending");
  if (batch.executionState === "no_op") return t("historyStatusNoOp");
  if (batch.executionState === "success") return t("historyStatusSuccess");
  return t("historyStatusUnavailable");
}

function restoreStateLabel(batch: OperationHistoryBatch, t: Translator) {
  if (batch.restoreState === "restored") return t("historyStatusRestored");
  if (batch.restoreState === "partially_restored") return t("historyStatusPartiallyRestored");
  if (batch.restoreState === "restorable") return t("historyStatusRestorable");
  if (batch.restoreState === "restore_failed") return t("historyStatusRestoreFailed");
  if (batch.restoreState === "restore_canceled") return t("historyStatusRestoreCanceled");
  if (batch.restoreState === "not_restored") return t("historyStatusNotRestored");
  return t("historyStatusUnavailable");
}

function BatchStateIcon({ state }: { state: OperationHistoryBatch["state"] }) {
  if (state === "restored") return <Check size={15} aria-hidden="true" />;
  if (state === "partially_restored" || state === "partial" || state === "restore_failed" || state === "restore_canceled") return <AlertCircle size={15} aria-hidden="true" />;
  if (state === "failed") return <CircleOff size={15} aria-hidden="true" />;
  if (state === "pending") return <LoaderCircle size={15} aria-hidden="true" className="animate-spin motion-reduce:animate-none" />;
  if (state === "no_op") return <MinusCircle size={15} aria-hidden="true" />;
  if (state === "restorable") return <RotateCcw size={15} aria-hidden="true" />;
  return <Circle size={15} aria-hidden="true" />;
}


export function HistoryBatchList({
  batches,
  activeBatchId,
  onActiveBatch,
  listRef,
  t
}: {
  batches: readonly OperationHistoryBatch[];
  activeBatchId: string;
  onActiveBatch: (id: string) => void;
  listRef?: RefObject<HTMLDivElement | null>;
  t: Translator;
}) {
  const activeIndex = Math.max(0, batches.findIndex((batch) => batch.id === activeBatchId));
  const internalListRef = useRef<HTMLDivElement | null>(null);
  const handleKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (!batches.length) return;
    let nextIndex = activeIndex;
    if (event.key === "ArrowDown") nextIndex = Math.min(batches.length - 1, activeIndex + 1);
    else if (event.key === "ArrowUp") nextIndex = Math.max(0, activeIndex - 1);
    else if (event.key === "PageDown") nextIndex = Math.min(batches.length - 1, activeIndex + 5);
    else if (event.key === "PageUp") nextIndex = Math.max(0, activeIndex - 5);
    else if (event.key === "Home") nextIndex = 0;
    else if (event.key === "End") nextIndex = batches.length - 1;
    else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      const batch = batches[activeIndex];
      if (batch) onActiveBatch(batch.id);
      return;
    } else return;
    event.preventDefault();
    const batch = batches[nextIndex];
    if (batch) {
      onActiveBatch(batch.id);
      requestAnimationFrame(() => document.getElementById(`history-batch-${batch.id}`)?.scrollIntoView?.({ block: "nearest" }));
    }
  };
  return (
    <div
      ref={listRef ?? internalListRef}
      className="v340-timeline grid pr-1"
      role="listbox"
      tabIndex={0}
      aria-label={t("historyBatches")}
      aria-activedescendant={activeBatchId ? `history-batch-${activeBatchId}` : undefined}
      onKeyDown={handleKeyDown}
    >
      {batches.map((batch) => {
        const active = batch.id === activeBatchId;
        const first = batch.logs[0];
        const opType = first?.operation_type ?? "";
        const isTrashOp = opType === "move_to_trash" || opType === "move_to_system_trash";
        const semanticTitle = `${first ? operationTypeLabel(first, t) : t("historyOperationSourceUnknown")} · ${formatCount(t, batch.total, { zero: "historyBatchItemsZero", one: "historyBatchItemsOne", other: "historyBatchItemsOther" })}`;
        const reviewCount = batch.logs.filter((log) => log.status === "manual_review" || log.restore_status === "manual_review").length;
        const issueCount = batch.logs.filter((log) => log.status !== "success" || log.restore_status === "manual_review" || isNoOpLog(log)).length;
        const formattedTime = relativeHistoryTime(batch.createdAt, t);
        return (
          <div
            id={`history-batch-${batch.id}`}
            key={batch.id}
            role="option"
            aria-selected={active}
            className={cn(
              "zc-history-batch-row grid grid-cols-[auto_minmax(0,1fr)] items-start gap-3 rounded-[var(--zc-radius-field)] border px-3.5 py-3 text-left transition-colors",
              active
                ? selectedFocusSurface
                : "border-transparent hover:border-[var(--zc-border)] hover:bg-[var(--zc-surface-raised)]"
            )}
            onClick={() => onActiveBatch(batch.id)}
          >
            <span
              className={cn(
                "zc-history-batch-icon",
                batch.executionState === "failed" || batch.restoreState === "restore_failed"
                  ? "is-danger"
                  : batch.restoreState === "restored"
                    ? "is-success"
                    : isTrashOp
                      ? "is-warn"
                      : "is-primary"
              )}
              aria-hidden="true"
            >
              {batch.restoreState === "restored" ? <RotateCcw size={14} /> : isTrashOp ? <Trash2 size={14} /> : batch.executionState === "failed" ? <BatchStateIcon state={batch.state} /> : <FolderInput size={14} />}
            </span>
            <div className="min-w-0">
              <strong className="block truncate text-[13.5px] font-semibold text-[var(--zc-text-primary)]">{semanticTitle}</strong>
              <div className="mt-1 flex min-w-0 flex-wrap items-center gap-1.5 text-[11.5px] text-[var(--zc-text-secondary)]">
                <time className="shrink-0 tabular-nums">{formattedTime}</time>
                <span aria-hidden="true">·</span>
                <span className="min-w-0 truncate" title={first ? formatDisplayPath(first.path_after || first.target_path) : undefined} aria-label={first ? formatDisplayPath(first.path_after || first.target_path) : t("historyBatch")}>
                  {first ? compactPath(friendlyHistoryPath(first.path_after || first.target_path), 56) : t("historyBatch")}
                </span>
                <span aria-hidden="true">·</span>
                <span className="zc-history-pill">{executionStateLabel(batch, t)}</span>
                {batch.restoreState === "restored" || batch.restoreState === "partially_restored" ? <span className="zc-history-pill">{restoreStateLabel(batch, t)}</span> : null}
                {batch.restorable > 0 ? <span className="zc-history-pill is-accent">{batch.restorable} {t("restorable")}</span> : null}
                {reviewCount > 0 && batch.executionState !== "manual_review" ? <span className="zc-history-pill is-warn">{t("historyStatusManualReview")} {reviewCount}</span> : null}
                {issueCount > 0 ? <span className="zc-history-pill is-warn">{t("historyFilterNeedsAttention")} {issueCount}</span> : null}
              </div>
            </div>
            <ChevronRight size={16} className="mt-1.5 text-[var(--zc-text-secondary)]" aria-hidden="true" />
          </div>
        );
      })}
    </div>
  );
}

function relativeHistoryTime(value: string, t: Translator): string {
  const ts = historyTime(value);
  if (!ts) return t("historyTimeUnavailable");
  const date = new Date(ts);
  const now = new Date();
  const time = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(date);
  if (date.toDateString() === now.toDateString()) return `${t("dateToday")} ${time}`;
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  if (date.toDateString() === yesterday.toDateString()) return `${t("dateYesterday")} ${time}`;
  if (date.getFullYear() === now.getFullYear()) {
    return new Intl.DateTimeFormat(undefined, { month: "long", day: "numeric", hour: "2-digit", minute: "2-digit" }).format(date);
  }
  return new Intl.DateTimeFormat(undefined, { year: "numeric", month: "2-digit", day: "2-digit" }).format(date);
}

function friendlyHistoryPath(path: string): string {
  return displayPathWithoutNamespace(path)
    .replace(/^[A-Za-z]:[\\/]/, "")
    .replace(/^Users[\\/][^\\/]+[\\/]/i, "")
    .replace(/\\/g, "/");
}

export function operationDisplayName(log: OperationLog) {
  return log.name_after || log.new_name || log.name_before || log.old_name || displayPathWithoutNamespace(log.path_after || log.target_path);
}
