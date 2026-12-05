import type { ReactNode } from "react";
import { Folder, HardDrive } from "lucide-react";
import { cn } from "../../../utils/tw";
import { formatBytes, formatBytesCompact } from "../../../utils/format";
import type { Translator } from "../../../types/ui";
import "./fileLibraryStatusBar.css";

export type StatusSelectionScope = "none" | "loaded" | "directory" | "all";

export function FileLibraryStatusBar({
  loadedCount,
  totalCount,
  selectionCount,
  selectionScope,
  selectedSize,
  folderTotalSize,
  finderMode = false,
  finderBreadcrumbs,
  availableBytes,
  language,
  statusText,
  sourceText,
  actions,
  live = false,
  t,
  className
}: {
  loadedCount: number;
  totalCount: number | null;
  selectionCount: number | null;
  selectionScope: StatusSelectionScope;
  selectedSize: number | null;
  folderTotalSize?: number | null;
  finderMode?: boolean;
  finderBreadcrumbs?: readonly string[];
  availableBytes?: number | null;
  language?: string;
  statusText?: string | null;
  sourceText?: string | null;
  actions?: ReactNode;
  live?: boolean;
  t: Translator;
  className?: string;
}) {
  const countText = statusCountText({ loadedCount, totalCount, t });
  const rawSelectionText = statusSelectionText({ selectionCount, selectionScope, selectedSize, t });
  const folderTotalText = folderDirectFilesSummary(folderTotalSize ?? null, selectionScope, t);
  const selectionText = folderTotalText ?? rawSelectionText;

  if (finderMode) {
    const finderRightCount = selectionScope !== "none" && selectionCount !== null && selectionCount > 0
      ? (language === "en" ? `${selectionCount.toLocaleString()} selected` : `已选择 ${selectionCount.toLocaleString()} 个项目`)
      : (language === "en" ? `${(totalCount ?? loadedCount).toLocaleString()} items` : `${(totalCount ?? loadedCount).toLocaleString()} 个项目`);
    const finderRightDisk = availableBytes != null
      ? ` · ${t("statusAvailableDisk").replace("{size}", formatBytes(availableBytes))}`
      : "";
    return (
      <footer className={cn("fl-status fl-status-finder", className)} data-file-library-status="true">
        <span className="fl-finder-path-crumbs">
          {(finderBreadcrumbs && finderBreadcrumbs.length > 0 ? finderBreadcrumbs : [countText]).map((crumb, idx) => (
            <span key={`${idx}:${crumb}`} className="fl-finder-crumb-item">
              {idx > 0 ? <span className="fl-finder-crumb-sep" aria-hidden="true">›</span> : null}
              {idx === 0 ? <HardDrive size={11.5} aria-hidden="true" className="fl-finder-crumb-ico is-drive" /> : <Folder size={11.5} aria-hidden="true" className="fl-finder-crumb-ico is-folder" />}
              <span>{crumb}</span>
            </span>
          ))}
        </span>
        <span className="fl-status-spacer" aria-hidden="true" />
        <span className="fl-finder-right-meta" data-selection-scope={selectionScope}>
          {finderRightCount}{finderRightDisk}
        </span>
      </footer>
    );
  }

  return (
    <footer className={cn("fl-status", className)} data-file-library-status="true">
      <span className="fl-status-count" title={countText}>{countText}</span>
      <span className="fl-status-selection" data-selection-scope={selectionScope}>{selectionText}</span>
      {statusText ? (
        <span
          className="fl-status-text"
          role={live ? "status" : undefined}
          aria-live={live ? "polite" : undefined}
          data-browse-enumeration-status={live ? "true" : undefined}
        >
          {statusText}
        </span>
      ) : null}
      <span className="fl-status-spacer" aria-hidden="true" />
      {sourceText ? <span className="fl-status-source" title={sourceText}>{sourceText}</span> : null}
      {actions ? <span className="fl-status-actions">{actions}</span> : null}
    </footer>
  );
}

export function folderDirectFilesSummary(
  folderTotalSize: number | null,
  selectionScope: StatusSelectionScope,
  t: Translator
): string | null {
  if (folderTotalSize === null || selectionScope !== "none") return null;
  return t("statusFolderDirectFiles").replace("{size}", formatBytesCompact(folderTotalSize));
}

export function statusCountText({
  loadedCount,
  totalCount,
  t
}: {
  loadedCount: number;
  totalCount: number | null;
  t: Translator;
}) {
  if (totalCount === null) return t("statusItems").replace("{count}", loadedCount.toLocaleString());
  if (totalCount === loadedCount) return t("statusItems").replace("{count}", totalCount.toLocaleString());
  return t("statusLoadedOfTotal")
    .replace("{loaded}", loadedCount.toLocaleString())
    .replace("{total}", totalCount.toLocaleString());
}

export function statusSelectionText({
  selectionCount,
  selectionScope,
  selectedSize,
  t
}: {
  selectionCount: number | null;
  selectionScope: StatusSelectionScope;
  selectedSize: number | null;
  t: Translator;
}) {
  if (selectionScope === "none") return t("statusNoSelection");
  // The whole-query selection is established but its exact count is still
  // pending: say so instead of reporting zero selected items.
  if (selectionCount === null) return t("statusSelectedAllPending");
  if (selectionCount <= 0) return t("statusNoSelection");
  const base = selectionScope === "all"
    ? t("statusSelectedAll").replace("{count}", selectionCount.toLocaleString())
    : selectionScope === "directory"
      ? t("statusSelectedDirectory").replace("{count}", selectionCount.toLocaleString())
      : t("statusSelected").replace("{count}", selectionCount.toLocaleString());
  return selectedSize === null ? base : `${base} · ${formatBytes(selectedSize)}`;
}
