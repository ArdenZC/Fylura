import { usePane } from "../workbench/PaneContext";
import { AlertTriangle, FileText, Folder, FolderOpen, LoaderCircle } from "lucide-react";
import { memo, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type MouseEvent } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { observeFileViewport } from "./observeFileViewport";
import { useVisibleAliases } from "../context/useMarkTargets";
import type { Language } from "../../../i18n";
import type { FileWorkspaceController } from "../../../fileWorkspace";
import type { ThumbnailRequest, ThumbnailVariant } from "../../../types/fileWorkspace";
import type { Translator } from "../../../types/ui";
import { formatBytesCompact, formatRelativeDate } from "../../../utils/format";
import { buttonSecondary, cn, virtualSpacer } from "../../../utils/tw";
import type {
  BrowsePresentationEntry,
  LibraryPresentationEntry,
  PresentationEntry
} from "../presentation/contracts";
import { fileKindToken } from "../presentation/fileKind";
import type { PresentationInteractionProjection, PresentationSelectionIntent } from "./interactionContracts";
import { entryClickIntent } from "./interactionAdapters";
import { FileSelectionToggle } from "./FileSelectionToggle";
import { resolvePresentationContextMenuTarget } from "./contextMenuTarget";
import { createThumbnailBlobUrl, releaseThumbnailBlobUrl } from "./thumbnailBlobUrl";
import { enqueueThumbnailLoad, type ThumbnailPriority } from "./thumbnailLoadQueue";
import { useBrowseMarqueeSelection } from "./useBrowseMarqueeSelection";
import "./sharedFileGrid.css";

const CELL_MIN_WIDTH = 144;
const CELL_MAX_WIDTH = 176;
const GRID_GAP = 12;
const GRID_ROW_HEIGHT = 204;
const GRID_OVERSCAN = 4;
const LOAD_MORE_ROW_THRESHOLD = 2;
let nextThumbnailRequest = 0;

export type GridLoadMoreDecision =
  | { kind: "none" }
  | { kind: "clamp"; rowIndex: number }
  | { kind: "load" };

/**
 * Keeps an exact-count grid's logical scrollbar from becoming a paging
 * authority. A far jump is repositioned to the loaded source boundary; only
 * a demand inside the bounded near-end window may request one more page.
 */
export function decideGridLoadMore({
  source,
  hasMore,
  isLoadingMore,
  loadedRowCount,
  lastVisibleRow,
  columns,
  scrollTop
}: {
  source: "library" | "browse";
  hasMore: boolean;
  isLoadingMore: boolean;
  loadedRowCount: number;
  lastVisibleRow: number;
  columns: number;
  scrollTop: number;
}): GridLoadMoreDecision {
  if (!hasMore || isLoadingMore || loadedRowCount === 0 || lastVisibleRow < 0) return { kind: "none" };
  if (source === "browse" && scrollTop === 0) return { kind: "none" };

  const safeColumns = Math.max(1, columns);
  const loadedBoundaryRow = Math.max(0, Math.ceil(loadedRowCount / safeColumns) - 1);
  if (lastVisibleRow > loadedBoundaryRow + GRID_OVERSCAN) return { kind: "clamp", rowIndex: loadedBoundaryRow };
  if (lastVisibleRow < loadedBoundaryRow - LOAD_MORE_ROW_THRESHOLD) return { kind: "none" };
  return { kind: "load" };
}

/** Maps CSS cell geometry to the existing backend semantic variants. */
export function thumbnailVariantForCell(width: number, devicePixelRatio: number): ThumbnailVariant {
  const physicalWidth = Math.max(1, width) * Math.max(1, devicePixelRatio);
  if (physicalWidth <= 128) return "small";
  if (physicalWidth <= 320) return "medium";
  return "large";
}

/** Cells actually backed by the logical row count; a partial last row must not
 * render ghost tiles after the final entry. */
export function gridCellsInRow(rowIndex: number, columns: number, rowCount: number) {
  const rowStart = rowIndex * Math.max(1, columns);
  return Math.min(Math.max(1, columns), Math.max(0, rowCount - rowStart));
}

function columnsForWidth(width: number) {
  if (width <= 0) return 1;
  const columns = Math.floor((width + GRID_GAP) / (CELL_MIN_WIDTH + GRID_GAP));
  return Math.max(1, Math.min(32, columns));
}

export function SharedFileGrid({
  interaction,
  language,
  t,
  controller,
  ariaLabel,
  emptyLabel,
  loadMoreLabel,
  loadingMoreLabel,
  onActivate,
  onEnter,
  onPreview,
  onContextMenu,
  onOpenContextMenu,
  onEscape,
  onBackgroundContextMenu,
  onNavigateUp,
  onRefresh,
  onTypeToSelect
}: {
  interaction: PresentationInteractionProjection;
  language: Language;
  t: Translator;
  controller: FileWorkspaceController;
  ariaLabel: string;
  emptyLabel?: string;
  loadMoreLabel?: string;
  loadingMoreLabel?: string;
  onActivate?: (entry: PresentationEntry, trigger: HTMLElement) => void | Promise<void>;
  onEnter?: (entry: PresentationEntry, trigger: HTMLElement) => void | Promise<void>;
  onPreview?: (entry: PresentationEntry, trigger: HTMLElement, event: KeyboardEvent<HTMLDivElement>) => boolean | void;
  onContextMenu?: (event: MouseEvent<HTMLDivElement>, entry: PresentationEntry, index: number) => void;
  onOpenContextMenu?: (entry: PresentationEntry, index: number) => void;
  onEscape?: () => boolean;
  onBackgroundContextMenu?: (event: MouseEvent<HTMLDivElement>) => void;
  onNavigateUp?: () => void;
  onRefresh?: () => void;
  onTypeToSelect?: (text: string) => void;
}) {
  const pane = usePane();
  const gridRef = useRef<HTMLDivElement | null>(null);
  const marquee = useBrowseMarqueeSelection(gridRef, interaction);
  const loadMoreInFlightRef = useRef(false);
  const typeAheadRef = useRef({ text: "", time: 0 });
  const [width, setWidth] = useState(0);
  const columns = columnsForWidth(width);
  const cellWidth = width > 0
    ? Math.max(CELL_MIN_WIDTH, (width - GRID_GAP * (columns - 1)) / columns)
    : CELL_MIN_WIDTH;
  const rowCount = Math.ceil(interaction.rowCount / columns);
  const rowVirtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => gridRef.current,
    observeElementRect: observeFileViewport,
    estimateSize: () => GRID_ROW_HEIGHT,
    overscan: GRID_OVERSCAN
  });
  const virtualRows = rowVirtualizer.getVirtualItems();
  const viewport = rowVirtualizer.range;
  const aliases = useVisibleAliases(virtualRows.flatMap(({ index }) =>
    Array.from({ length: gridCellsInRow(index, columns, interaction.rowCount) }, (_, column) =>
      interaction.entryAt(index * columns + column)).filter((entry): entry is BrowsePresentationEntry => entry?.source === "browse")));
  const lastVisibleRow = virtualRows.at(-1)?.index ?? -1;
  const focusedRow = interaction.focusedIndex < 0 ? -1 : Math.floor(interaction.focusedIndex / columns);
  const focusedIsMounted = focusedRow >= 0 && virtualRows.some((row) => row.index === focusedRow);
  const focusedEntry = focusedIsMounted ? interaction.entryAt(interaction.focusedIndex) : undefined;

  // Comparison can focus an already loaded row outside the current viewport.
  useEffect(() => {
    if (interaction.source === "browse" && focusedRow >= 0) rowVirtualizer.scrollToIndex(focusedRow, { align: "auto" });
  }, [interaction.source, focusedRow, rowVirtualizer]);

  useLayoutEffect(() => {
    const element = gridRef.current;
    if (!element) return;
    const updateWidth = () => {
      const width = element.clientWidth;
      if (width > 0) setWidth(width);
    };
    updateWidth();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(updateWidth);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const decision = decideGridLoadMore({
      source: interaction.source,
      hasMore: interaction.hasMore,
      isLoadingMore: interaction.isLoadingMore,
      loadedRowCount: interaction.loadedRowCount,
      lastVisibleRow,
      columns,
      scrollTop: gridRef.current?.scrollTop ?? 0
    });
    if (decision.kind === "clamp") {
      rowVirtualizer.scrollToIndex(decision.rowIndex, { align: "auto" });
      return;
    }
    if (decision.kind !== "load") return;
    if (loadMoreInFlightRef.current) return;
    loadMoreInFlightRef.current = true;
    Promise.resolve(interaction.actions.loadMore()).catch(() => undefined).finally(() => {
      loadMoreInFlightRef.current = false;
    });
  }, [
    columns,
    interaction.actions.loadMore,
    interaction.hasMore,
    interaction.isLoadingMore,
    interaction.loadedRowCount,
    interaction.source,
    lastVisibleRow,
    rowVirtualizer
  ]);

  function handleKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.target !== event.currentTarget || event.defaultPrevented || event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (!event.ctrlKey && !event.metaKey && !event.shiftKey &&
        (event.altKey ? event.key === "ArrowUp" : event.key === "Backspace")) {
      if (onNavigateUp) {
        event.preventDefault();
        onNavigateUp();
      }
      return;
    }
    if (event.key === "F5" || ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "r")) {
      if (onRefresh) {
        event.preventDefault();
        onRefresh();
      }
      return;
    }
    if (interaction.source === "browse" && !event.nativeEvent.isComposing && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey && event.key.length === 1 && !/\s/u.test(event.key)) {
      const now = Date.now();
      const prefix = now - typeAheadRef.current.time < 700 ? typeAheadRef.current.text + event.key : event.key;
      typeAheadRef.current = { text: prefix, time: now };
      onTypeToSelect?.(prefix);
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "a") {
      event.preventDefault();
      interaction.actions.selectAll();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.shiftKey && event.key.toLowerCase() === "i") {
      if (interaction.actions.invertSelection) {
        event.preventDefault();
        interaction.actions.invertSelection();
      }
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      if (!onEscape?.()) interaction.actions.clearSelection();
      return;
    }
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      event.preventDefault();
      const target = resolvePresentationContextMenuTarget(interaction);
      if (target) onOpenContextMenu?.(target.entry, target.index);
      return;
    }

    if (event.altKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) return;
    if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(event.key)) {
      event.preventDefault();
      const nextIndex = nextGridIndex(event.key, interaction.focusedIndex, interaction.loadedRowCount, columns, gridRef.current);
      const entry = interaction.entryAt(nextIndex);
      if (!entry) return;
      if (event.shiftKey) selectGridEntry(interaction, entry, nextIndex, "range");
      else focusGridEntry(interaction, entry, nextIndex);
      rowVirtualizer.scrollToIndex(Math.floor(nextIndex / columns), {
        align: event.key === "PageUp" || event.key === "PageDown" ? "start" : "auto"
      });
      return;
    }

    if (event.key === "Enter") {
      const index = interaction.focusedIndex >= 0 ? interaction.focusedIndex : 0;
      const entry = interaction.entryAt(index);
      if (entry !== undefined && onEnter) {
        event.preventDefault();
        void onEnter(entry, gridRef.current ?? document.body);
      }
      return;
    }

    if (event.key === " " || event.key === "Space") {
      if (event.repeat || interaction.focusedIndex < 0) return;
      const index = interaction.focusedIndex;
      const entry = interaction.entryAt(index);
      const handled = entry !== undefined && onPreview?.(entry, gridRef.current ?? document.body, event) === true;
      if (handled) event.preventDefault();
    }
  }

  return (
    <div className="shared-file-grid-shell">
      <div
        ref={gridRef}
        className="shared-file-grid"
        role="grid"
        tabIndex={0}
        aria-label={ariaLabel}
        aria-multiselectable="true"
        aria-rowcount={interaction.source === "browse" && interaction.hasMore ? undefined : rowCount}
        aria-colcount={columns}
        aria-busy={interaction.isLoadingMore}
        aria-activedescendant={focusedEntry === undefined ? undefined : gridCellDomId(focusedEntry, pane?.id)}
        data-shared-file-grid="true"
        data-shared-file-grid-source={interaction.source}
        data-file-library-grid-columns={columns}
        data-file-library-grid-logical-count={interaction.rowCount}
        data-file-library-grid-loaded-count={interaction.loadedRowCount}
        data-file-library-grid-mounted-rows={virtualRows.length}
        data-file-library-grid-has-more={interaction.hasMore ? "true" : "false"}
        data-browse-grid={interaction.source === "browse" ? "true" : undefined}
        onKeyDown={handleKeyDown}
        onClick={marquee.onBackgroundClick}
        onPointerDown={marquee.onPointerDown}
        onPointerMove={marquee.onPointerMove}
        onPointerUp={marquee.onPointerUp}
        onPointerCancel={marquee.onPointerCancel}
        onLostPointerCapture={marquee.onPointerCancel}
        onContextMenu={(event) => {
          if (!(event.target instanceof Element) || !event.target.closest("[data-file-entry-kind]")) onBackgroundContextMenu?.(event);
        }}
      >
        {marquee.overlay}
        {interaction.rowCount === 0 ? (
          <div className="shared-file-grid-empty">{emptyLabel ?? t("browseUnknownValue")}</div>
        ) : (
          <div className={virtualSpacer} style={{ height: `${rowVirtualizer.getTotalSize()}px` }}>
            {virtualRows.map((virtualRow) => (
              <div
                key={virtualRow.key}
                className="shared-file-grid-row"
                role="row"
                aria-rowindex={virtualRow.index + 1}
                style={{
                  ...rowStyle(virtualRow.start, virtualRow.size),
                  gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`
                }}
              >
                {Array.from({ length: gridCellsInRow(virtualRow.index, columns, interaction.rowCount) }, (_, columnIndex) => {
                  const index = virtualRow.index * columns + columnIndex;
                  const entry = index < interaction.rowCount ? interaction.entryAt(index) : undefined;
                  return entry === undefined ? (
                    <div key={`unloaded-${index}`} className="shared-file-grid-cell shared-file-grid-cell-unloaded" role="gridcell" aria-hidden="true" />
                  ) : (
                    <SharedFileGridCell
                      key={entry.renderKey}
                      entry={entry}
                      alias={aliases.get(entry.renderKey)}
                      index={index}
                      selected={isGridEntrySelected(interaction, entry)}
                      focused={isGridEntryFocused(interaction, entry)}
                      overscan={!!viewport && (virtualRow.index < viewport.startIndex || virtualRow.index > viewport.endIndex)}
                      cellWidth={cellWidth}
                      language={language}
                      t={t}
                      controller={controller}
                      columnIndex={columnIndex}
                      onEntryClick={(event) => {
                        const intent = entryClickIntent(entry, event);
                        if (!intent) return;
                        gridRef.current?.focus({ preventScroll: true });
                        if (intent === "activate") void onActivate?.(entry, event.currentTarget);
                        else selectGridEntry(interaction, entry, index, intent);
                      }}
                      onContextMenu={(event) => onContextMenu?.(event, entry, index)}
                    />
                  );
                })}
              </div>
            ))}
          </div>
        )}
      </div>
      {interaction.hasMore ? (
        <button
          className={cn(buttonSecondary, "shared-file-grid-load-more")}
          type="button"
          disabled={interaction.isLoadingMore}
          onClick={() => void interaction.actions.loadMore()}
        >
          {interaction.isLoadingMore
            ? loadingMoreLabel ?? t("browseEnumerationLoadingMore")
            : loadMoreLabel ?? t("browseLoadMore")}
        </button>
      ) : null}
    </div>
  );
}

const SharedFileGridCell = memo(function SharedFileGridCell({
  entry,
  alias,
  index,
  selected,
  focused,
  overscan,
  cellWidth,
  language,
  t,
  controller,
  columnIndex,
  onEntryClick,
  onContextMenu
}: {
  entry: PresentationEntry;
  alias?: string;
  index: number;
  selected: boolean;
  focused: boolean;
  overscan: boolean;
  cellWidth: number;
  language: Language;
  t: Translator;
  controller: FileWorkspaceController;
  columnIndex: number;
  onEntryClick: (event: MouseEvent<HTMLDivElement>) => void;
  onContextMenu: (event: MouseEvent<HTMLDivElement>) => void;
}) {
  const pane = usePane();
  const devicePixelRatio = typeof window === "undefined" ? 1 : window.devicePixelRatio || 1;
  const variant = thumbnailVariantForCell(cellWidth, devicePixelRatio);
  const { thumbnail, setThumbnail, settledImageUrlRef } = useEntryThumbnail(
    controller, entry, variant, overscan ? "overscan" : "visible"
  );

  const isDirectory = entry.entryKind === "directory";
  const kindLabel = isDirectory ? t("browseFolder") : t("browseFile");
  const missingLabel = entry.source === "library" && entry.availability === "missing"
    ? t("libraryFileNotFound")
    : undefined;
  const details = [
    missingLabel,
    entry.typeHint,
    entry.size === undefined ? undefined : formatBytesCompact(entry.size),
    entry.modifiedAt === undefined ? undefined : formatRelativeDate(String(entry.modifiedAt), language)
  ].filter(Boolean).join(" · ");
  const statusLabel = thumbnail.kind === "loading"
    ? t("fileLibraryThumbnailLoading")
    : thumbnail.kind === "unavailable"
      ? t("fileLibraryThumbnailUnavailable")
      : undefined;

  return (
    <div
      id={gridCellDomId(entry, pane?.id)}
      className={cn("shared-file-grid-cell", selected && "is-selected", focused && "is-focused", missingLabel && "is-missing")}
      data-file-entry-kind={entry.entryKind}
      data-file-entry-name={entry.displayName}
      role="gridcell"
      tabIndex={-1}
      aria-selected={selected}
      aria-colindex={columnIndex + 1}
      aria-label={`${entry.displayName}, ${kindLabel}${statusLabel ? `, ${statusLabel}` : ""}${alias ? `, ${t("inspectorAlias")} ${alias}` : ""}`}
      data-grid-cell="true"
      data-grid-cell-index={index}
      data-grid-cell-status={isDirectory ? "directory" : thumbnail.kind}
      data-library-grid-row={entry.source === "library" ? entry.entryRef.fileId : undefined}
      data-browse-grid-entry={entry.source === "browse" ? "true" : undefined}
      data-browse-session-id={entry.source === "browse" ? entry.entryRef.browseSessionId : undefined}
      data-browse-grid-entry-id={entry.source === "browse" ? entry.entryRef.entryId : undefined}
      data-browse-grid-entry-kind={entry.source === "browse" ? entry.entryKind : undefined}
      onClick={onEntryClick}
      onDoubleClick={onEntryClick}
      onContextMenu={onContextMenu}
    >
      {entry.source === "browse" && <FileSelectionToggle selected={selected} />}
      <div className="shared-file-grid-thumbnail" data-file-kind={fileKindToken(entry, isDirectory)} aria-hidden="true">
        {thumbnail.kind === "ready" ? (
          <img
            src={thumbnail.url}
            alt=""
            onLoad={() => { settledImageUrlRef.current = thumbnail.url; }}
            onError={() => {
              settledImageUrlRef.current = thumbnail.url;
              setThumbnail({ kind: "unavailable" });
            }}
          />
        ) : null}
        {thumbnail.kind === "loading" ? <LoaderCircle className="shared-file-grid-thumbnail-spinner" size={22} /> : null}
        {isDirectory ? <Folder size={32} strokeWidth={1.6} /> : thumbnail.kind !== "ready" ? <FileText size={30} strokeWidth={1.5} /> : null}
        {missingLabel ? <AlertTriangle className="shared-file-grid-warning-icon" size={14} /> : null}
        {isDirectory && entry.source === "browse" ? <FolderOpen className="shared-file-grid-folder-hint" size={14} /> : null}
      </div>
      <div className="shared-file-grid-name" data-entry-name title={entry.displayName}>{entry.displayName}</div>
      {details || alias ? <div className={cn("shared-file-grid-details", missingLabel && "shared-file-grid-warning")}
        title={[alias, details].filter(Boolean).join(" · ")}>{alias && <bdi>{t("inspectorAlias")} {alias}{details ? " · " : ""}</bdi>}{details}</div> : null}
    </div>
  );
});

/** Use the same admission, cancellation and blob lifetime for grid and inspector. */
export function useEntryThumbnail(
  controller: FileWorkspaceController,
  entry: PresentationEntry,
  variant: ThumbnailVariant,
  priority: ThumbnailPriority = "inspector"
) {
  const pane = usePane();
  const paneId = pane?.id;
  const [thumbnail, setThumbnail] = useState<ThumbnailState>({ kind: "idle" });
  const settledImageUrlRef = useRef<string | null>(null);
  const objectUrlRef = useRef<string | undefined>(undefined);
  const priorityRef = useRef(priority);
  const sourceKey = presentationSourceKey(entry);
  const canRequest = (pane?.visible ?? true) && canRequestThumbnail(entry);

  // Reorder pending work on scroll without resetting a mounted image.
  useLayoutEffect(() => { priorityRef.current = priority; }, [priority]);

  useEffect(() => {
    // Decode errors remove the img but can leave its cell mounted indefinitely.
    const url = objectUrlRef.current;
    if (thumbnail.kind === "unavailable" && url && settledImageUrlRef.current === url) {
      objectUrlRef.current = undefined;
      releaseThumbnailBlobUrl(url, true);
    }
  }, [thumbnail.kind]);

  useEffect(() => {
    let alive = true;
    let inFlight = false;
    const requestId = `grid-thumbnail-${++nextThumbnailRequest}`;

    setThumbnail({ kind: canRequest ? "loading" : "unavailable" });
    const requestSource = thumbnailSourceFor(entry);
    if (!canRequest || requestSource === undefined) {
      return () => {
        alive = false;
      };
    }

    const request: ThumbnailRequest = {
      requestId,
      source: requestSource,
      variant,
      workClass: "interactive",
      ...(entry.source === "browse" ? { sessionId: entry.entryRef.browseSessionId } : {})
    };
    const epoch = controller.session?.requestEpoch;
    const dequeue = enqueueThumbnailLoad({
      paneId,
      priority: () => priorityRef.current,
      async run() {
        // Never begin old demand under a new workspace epoch.
        if (controller.session?.requestEpoch !== epoch) {
          setThumbnail({ kind: "unavailable" });
          return;
        }
        inFlight = true;
        try {
          const artifact = await controller.requestThumbnail(request);
          if (!alive) return;
          if (artifact === null || controller.session?.requestEpoch !== epoch
            || typeof URL === "undefined" || typeof URL.createObjectURL !== "function") {
            setThumbnail({ kind: "unavailable" });
            return;
          }
          const nextUrl = createThumbnailBlobUrl(artifact.bytes);
          if (!alive) {
            releaseThumbnailBlobUrl(nextUrl, true);
            return;
          }
          objectUrlRef.current = nextUrl;
          setThumbnail({ kind: "ready", url: nextUrl });
        } catch {
          if (alive) setThumbnail({ kind: "unavailable" });
        } finally {
          inFlight = false;
        }
      }
    });

    return () => {
      alive = false;
      dequeue();
      const objectUrl = objectUrlRef.current;
      if (objectUrl !== undefined) {
        objectUrlRef.current = undefined;
        // A fast Grid/List or pagination switch can unmount <img> during its
        // blob fetch. Retain the URL until a detached image settles instead of
        // revoking the resource while Chromium may still be reading it.
        releaseThumbnailBlobUrl(objectUrl, settledImageUrlRef.current === objectUrl);
      }
      if (inFlight) void controller.cancelThumbnail(requestId).catch(() => undefined);
    };
  }, [canRequest, controller, entry.entryKind, entry.materialization, entry.source, entry.source === "library" ? entry.availability : entry.entryRef.browseSessionId, paneId, sourceKey, variant]);

  return { thumbnail, setThumbnail, settledImageUrlRef };
}

type ThumbnailState =
  | { kind: "idle" }
  | { kind: "loading" }
  | { kind: "ready"; url: string }
  | { kind: "unavailable" };

export function canRequestThumbnail(entry: PresentationEntry) {
  if (entry.entryKind === "directory") return false;
  if (entry.source === "library" && entry.availability !== "available") return false;
  return entry.materialization === undefined
    || entry.materialization === "local"
    || entry.materialization === "boundary_readable";
}

function thumbnailSourceFor(entry: PresentationEntry): ThumbnailRequest["source"] | undefined {
  if (!canRequestThumbnail(entry)) return undefined;
  return entry.entryRef;
}

function presentationSourceKey(entry: PresentationEntry) {
  return entry.source === "library"
    ? `managed:${entry.entryRef.fileId}`
    : `browse:${entry.entryRef.browseSessionId}:${entry.entryRef.entryId}`;
}

function selectGridEntry(
  interaction: PresentationInteractionProjection,
  entry: PresentationEntry,
  index: number,
  intent: PresentationSelectionIntent
) {
  if (interaction.source === "library" && entry.source === "library") interaction.actions.select(entry, index, intent);
  if (interaction.source === "browse" && entry.source === "browse") interaction.actions.select(entry, index, intent);
}

function focusGridEntry(interaction: PresentationInteractionProjection, entry: PresentationEntry, index: number) {
  if (interaction.source === "library" && entry.source === "library") interaction.actions.focus(entry, index);
  if (interaction.source === "browse" && entry.source === "browse") interaction.actions.focus(entry, index);
}

function isGridEntrySelected(interaction: PresentationInteractionProjection, entry: PresentationEntry) {
  if (interaction.source === "library" && entry.source === "library") return interaction.isSelected(entry);
  if (interaction.source === "browse" && entry.source === "browse") return interaction.isSelected(entry);
  return false;
}

function isGridEntryFocused(interaction: PresentationInteractionProjection, entry: PresentationEntry) {
  if (interaction.source === "library" && entry.source === "library") return interaction.isFocused(entry);
  if (interaction.source === "browse" && entry.source === "browse") return interaction.isFocused(entry);
  return false;
}

export function nextGridIndex(
  key: string,
  focusedIndex: number,
  loadedRowCount: number,
  columns: number,
  scrollElement: HTMLElement | null
) {
  if (loadedRowCount === 0) return -1;
  const safeColumns = Math.max(1, columns);
  const page = Math.max(1, Math.floor((scrollElement?.clientHeight ?? GRID_ROW_HEIGHT * 3) / GRID_ROW_HEIGHT) - 1) * safeColumns;
  if (focusedIndex < 0) {
    if (key === "End") return loadedRowCount - 1;
    return 0;
  }
  const nextIndex = key === "ArrowLeft"
    ? focusedIndex - 1
    : key === "ArrowRight"
      ? focusedIndex + 1
      : key === "ArrowUp"
        ? focusedIndex - safeColumns
        : key === "ArrowDown"
          ? focusedIndex + safeColumns
          : key === "PageUp"
            ? focusedIndex - page
            : key === "PageDown"
              ? focusedIndex + page
              : key === "Home"
                ? Math.floor(focusedIndex / safeColumns) * safeColumns
                : key === "End"
                  ? Math.min(loadedRowCount - 1, Math.floor(focusedIndex / safeColumns) * safeColumns + safeColumns - 1)
                  : focusedIndex;
  return Math.max(0, Math.min(loadedRowCount - 1, nextIndex));
}

function rowStyle(start: number, size: number): CSSProperties {
  return { height: `${size}px`, transform: `translateY(${start}px)` };
}

function gridCellDomId(entry: PresentationEntry, paneId?: string) {
  const prefix = paneId ? `${paneId}-` : "";
  return entry.source === "library"
    ? `${prefix}library-grid-cell-${entry.entryRef.fileId}`
    : `${prefix}browse-grid-cell-${entry.entryRef.entryId}`;
}
