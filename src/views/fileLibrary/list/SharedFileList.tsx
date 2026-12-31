import { usePane } from "../workbench/PaneContext";
import { displayPathWithoutNamespace } from "../../../utils/viewHelpers";
import { useAppStore } from "../../../store/useAppStore";
import {
  AlertTriangle,
  FileCode,
  FileSpreadsheet,
  FileText,
  Film,
  Folder,
  FolderOpen,
  Image,
  Music,
  Package,
  Presentation,
  Star
} from "lucide-react";
import { useMarkTargets } from "../context/useMarkTargets";
import { getAllBrowseTags, type BrowsePersonalMark, useBrowsePersonalMarksSnapshot } from "../context/browsePersonalMarksStore";
import { memo, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type MouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import { useAppearance } from "../../../appearance/preferences";
import { useVirtualizer } from "@tanstack/react-virtual";
import { observeFileViewport } from "./observeFileViewport";
import type { BrowseSortSpec } from "../../../types/fileWorkspace";
import type { Language } from "../../../i18n";
import type { Translator } from "../../../types/ui";
import { formatBytesCompact, formatDate, formatRelativeDate } from "../../../utils/format";
import { entryTypeLabel } from "../presentation/entryTypeLabel";
import { buttonSecondary, cn, virtualSpacer } from "../../../utils/tw";
import type {
  BrowsePresentationEntry,
  LibraryPresentationEntry,
  PresentationEntry
} from "../presentation/contracts";
import { fileKindToken } from "../presentation/fileKind";
import type { PresentationInteractionProjection, PresentationSelectionIntent } from "./interactionContracts";
import { entryClickIntent } from "./interactionAdapters";
import { FileSelectionToggle, PlainSelectionContext } from "./FileSelectionToggle";
import { resolvePresentationContextMenuTarget } from "./contextMenuTarget";
import { useBrowseMarqueeSelection } from "./useBrowseMarqueeSelection";
import "./sharedFileList.css";

/** v3.40 row ladder: 46 standard, 36 compact (DESIGN-SPEC §2.3). */
const ROW_HEIGHT_DEFAULT = 46;
const ROW_HEIGHT_COMPACT = 36;
const CHECKBOX_COLUMN_WIDTH = 22;
const OVERSCAN = 8;
const LOAD_MORE_THRESHOLD = 4;
// v3.40 list columns: name / type / modified / size. Creation time lives in
// the Inspector, not as a fifth table column (DESIGN-SPEC §5.2).
const LIST_COLUMN_MIN_WIDTHS = [180, 68, 100, 64] as const;
/** Below this container width the decorative type column is dropped. */
const TYPE_COLUMN_MIN_CONTAINER = 540;
/** Below this width the modified time gives way to the name and size. */
const MODIFIED_COLUMN_MIN_CONTAINER = 620;
/** Below this width only the name survives. */
const SIZE_COLUMN_MIN_CONTAINER = 360;

const DEFAULT_LIST_COLUMN_WIDTHS = [290, 110, 150, 104] as const;

// Fit visible metadata into the actual row, keeping stored preferences for wider windows.
export function fitListWidths(preferred: number[], visible: number[], budget: number, nameFloor: number) {
  const widths = [...preferred];
  const sum = (values: readonly number[]) => visible.reduce((n, i) => n + values[i]!, 0);
  const minimum = sum(LIST_COLUMN_MIN_WIDTHS);
  const spare = Math.max(0, budget - nameFloor - minimum);
  const extra = sum(preferred) - minimum;
  if (extra > spare) {
    for (const i of visible) {
      const min = LIST_COLUMN_MIN_WIDTHS[i]!;
      widths[i] = min + Math.floor((preferred[i]! - min) * spare / extra);
    }
  }
  widths[0] = Math.max(0, budget - sum(widths));
  return widths;
}

// Use the nearest track first, then pass excess motion to the next visible
// neighbour. A narrow type or date column must not pin the name divider.
export function listDivider(widths: number[], tracks: number[], left: number, nameFloor: number) {
  const split = tracks.indexOf(left) + 1;
  const before = tracks.slice(0, split).reverse();
  const after = tracks.slice(split);
  const room = (i: number) => Math.max(0, widths[i]! - (i === 0 ? nameFloor : LIST_COLUMN_MIN_WIDTHS[i]!));
  const spare = (side: number[]) => side.reduce((sum, i) => sum + room(i), 0);
  const position = before.reduce((sum, i) => sum + widths[i]!, 0);
  const lower = position - Math.min(spare(before), 1200 - widths[after[0]!]!);
  const upper = position + Math.min(spare(after), left ? 1200 - widths[left]! : Infinity);
  const move = (delta: number) => {
    const change = Math.max(lower, Math.min(upper, position + Math.round(delta))) - position;
    if (!change) return widths;
    const next = [...widths];
    const receiver = change > 0 ? left : after[0]!;
    let remaining = Math.abs(change);
    next[receiver] = widths[receiver]! + remaining;
    for (const i of change > 0 ? after : before) {
      const used = Math.min(remaining, room(i));
      next[i] = widths[i]! - used;
      remaining -= used;
      if (!remaining) break;
    }
    return next;
  };
  return { lower, upper, position, move };
}

function readListColumnWidths() {
  try {
    const parsed = JSON.parse(window.localStorage.getItem("fylura.files.listColumnWidths") ?? "null");
    if (Array.isArray(parsed) && parsed.length === LIST_COLUMN_MIN_WIDTHS.length && parsed.every((value, index) => Number.isFinite(value) && value >= LIST_COLUMN_MIN_WIDTHS[index]! && value <= 1200)) {
      return parsed as number[];
    }
    // Migrate the previous five-column snapshot (name/type/created/modified/size).
    if (Array.isArray(parsed) && parsed.length === 5) {
      const migrated = [parsed[0], parsed[1], parsed[3], parsed[4]];
      if (migrated.every((value, index) => Number.isFinite(value) && value >= LIST_COLUMN_MIN_WIDTHS[index]! && value <= 1200)) {
        return migrated as number[];
      }
    }
  } catch { /* Use the default list geometry when storage is unavailable. */ }
  return [...DEFAULT_LIST_COLUMN_WIDTHS];
}

/**
 * Whether every currently loaded row is selected.
 *
 * Counts alone are not enough: a whole-query selection can exclude rows that
 * are still loaded, and a loaded page can be larger than the source's reported
 * selection. The answer comes from the source's membership predicate.
 */
export function loadedSelectionState(interaction: PresentationInteractionProjection) {
  let selected = 0;
  for (let index = 0; index < interaction.loadedRowCount; index += 1) {
    if (interaction.source === "browse") {
      const entry = interaction.entryAt(index);
      if (entry !== undefined && interaction.isSelected(entry)) selected += 1;
    } else {
      const entry = interaction.entryAt(index);
      if (entry !== undefined && interaction.isSelected(entry)) selected += 1;
    }
  }
  const all = interaction.loadedRowCount > 0 && selected === interaction.loadedRowCount;
  return { selected, all, some: selected > 0 && !all };
}

export function listRowHeight(density: string | undefined, liquid = false, browse = false) {
  if (browse) return density === "compact" ? 32 : 38;
  if (liquid) return density === "compact" ? 34 : 44;
  return density === "compact" ? ROW_HEIGHT_COMPACT : ROW_HEIGHT_DEFAULT;
}

/** Which optional columns fit the current container. Tracks and cells are
 * dropped together so a hidden column never leaves an empty rail behind. */
export function listColumnSet(containerWidth: number) {
  const fits = (minimum: number) => containerWidth <= 0 || containerWidth >= minimum;
  const showType = fits(TYPE_COLUMN_MIN_CONTAINER);
  // Narrow panes keep the two columns a file browser is actually read for:
  // the name and the size. Modified time is the first to go.
  const showModified = fits(MODIFIED_COLUMN_MIN_CONTAINER);
  const showSize = fits(SIZE_COLUMN_MIN_CONTAINER);
  return { showType, showModified, showSize };
}

/** Name floor: narrower panes give the name less room before it truncates. */
export function listNameMinWidth(containerWidth: number) {
  if (containerWidth > 0 && containerWidth < 360) return 120;
  if (containerWidth > 0 && containerWidth < 620) return 150;
  return LIST_COLUMN_MIN_WIDTHS[0];
}

export type ListLoadMoreDecision =
  | { kind: "none" }
  | { kind: "clamp"; rowIndex: number }
  | { kind: "load" };

/**
 * Keeps an exact-count list's logical scrollbar from becoming a paging
 * authority. A far jump is repositioned to the loaded source boundary; only
 * a demand inside the bounded near-end window may request one more page.
 */
export function decideListLoadMore({
  source,
  hasMore,
  isLoadingMore,
  loadedRowCount,
  lastVisibleIndex,
  scrollTop
}: {
  source: "library" | "browse";
  hasMore: boolean;
  isLoadingMore: boolean;
  loadedRowCount: number;
  lastVisibleIndex: number;
  scrollTop: number;
}): ListLoadMoreDecision {
  if (!hasMore || isLoadingMore || loadedRowCount === 0 || lastVisibleIndex < 0) return { kind: "none" };
  if (source === "browse" && scrollTop === 0) return { kind: "none" };

  const loadedBoundaryIndex = loadedRowCount - 1;
  if (lastVisibleIndex > loadedBoundaryIndex + OVERSCAN) {
    return { kind: "clamp", rowIndex: loadedBoundaryIndex };
  }
  if (lastVisibleIndex < loadedBoundaryIndex - LOAD_MORE_THRESHOLD) return { kind: "none" };
  return { kind: "load" };
}

export function SharedFileList({
  interaction,
  language,
  t,
  ariaLabel,
  emptyLabel,
  loadMoreLabel,
  loadingMoreLabel,
  loadedAllLabel,
  onActivate,
  onEnter,
  onPreview,
  onContextMenu,
  onOpenContextMenu,
  onEscape,
  onBackgroundContextMenu,
  onNavigateUp,
  onRefresh,
  onTypeToSelect,
  sort,
  onSort
}: {
  interaction: PresentationInteractionProjection;
  language: Language;
  t: Translator;
  ariaLabel: string;
  emptyLabel?: string;
  loadMoreLabel?: string;
  loadingMoreLabel?: string;
  loadedAllLabel?: string;
  onActivate?: (entry: PresentationEntry, trigger: HTMLElement) => void | Promise<void>;
  onEnter?: (entry: PresentationEntry, trigger: HTMLElement) => void | Promise<void>;
  onPreview?: (entry: PresentationEntry, trigger: HTMLElement, event: KeyboardEvent<HTMLDivElement>) => boolean | void;
  onContextMenu?: (
    event: MouseEvent<HTMLDivElement>,
    entry: PresentationEntry,
    index: number
  ) => void;
  onOpenContextMenu?: (entry: PresentationEntry, index: number) => void;
  onEscape?: () => boolean;
  onBackgroundContextMenu?: (event: MouseEvent<HTMLDivElement>) => void;
  onNavigateUp?: () => void;
  onRefresh?: () => void;
  onTypeToSelect?: (text: string) => void;
  sort?: BrowseSortSpec;
  onSort?: (field: BrowseSortSpec["field"]) => void;
}) {
  const pane = usePane();
  const marks = useBrowsePersonalMarksSnapshot();
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const resizeRef = useRef<{ startX: number; original: number[]; move: (delta: number) => number[] } | null>(null);
  const [columnWidths, setColumnWidths] = useState(readListColumnWidths);

  const marquee = useBrowseMarqueeSelection(scrollRef, interaction);
  const loadMoreInFlightRef = useRef(false);
  const typeAheadRef = useRef({ text: "", time: 0 });
  const density = useAppStore((state) => state.density);
  const liquid = useAppearance(s => s.value.style === "liquid");
  const rowHeight = listRowHeight(pane?.wideMultiPane ? "compact" : density, liquid, interaction.source === "browse");
  const shellRef = useRef<HTMLDivElement | null>(null);
  const [containerWidth, setContainerWidth] = useState(0);
  const rowVirtualizer = useVirtualizer({
    count: interaction.rowCount,
    getScrollElement: () => scrollRef.current,
    observeElementRect: observeFileViewport,
    estimateSize: () => rowHeight,
    overscan: OVERSCAN
  });

  // A density change alters every row's height, so the virtualiser must
  // re-measure instead of keeping the previous estimate.
  const previousHeight = useRef(rowHeight);
  useLayoutEffect(() => {
    const element = scrollRef.current;
    const anchor = (element?.scrollTop ?? 0) / previousHeight.current;
    rowVirtualizer.measure();
    if (element && previousHeight.current !== rowHeight) element.scrollTop = anchor * rowHeight;
    previousHeight.current = rowHeight;
  }, [rowHeight, rowVirtualizer]);

  const [rowSpace, setRowSpace] = useState({ width: 0, gap: 10 });
  useLayoutEffect(() => {
    const shell = shellRef.current;
    const list = scrollRef.current;
    const header = shell?.querySelector<HTMLElement>(".shared-file-list-header");
    if (!shell || !list || !header) return;
    const measure = () => {
      const shellWidth = shell.clientWidth;
      if (!shellWidth) return;
      setContainerWidth(shellWidth);
      const css = getComputedStyle(header);
      const width = list.clientWidth - (parseFloat(css.paddingLeft) || 0) - (parseFloat(css.paddingRight) || 0);
      const gap = parseFloat(css.columnGap) || 10;
      setRowSpace(old => old.width === width && old.gap === gap ? old : { width, gap });
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(list);
    return () => observer.disconnect();
  }, []);
  const virtualItems = rowVirtualizer.getVirtualItems();
  const candidates = Object.keys(marks).length ? virtualItems.flatMap(({ index }) => {
    const entry = interaction.entryAt(index);
    return entry?.source === "browse" && entry.entryKind === "file" ? [entry] : [];
  }).slice(0, 128) : [];
  const targets = useMarkTargets(candidates);
  const rowMarks = new Map(candidates.map((entry, i) => [entry.renderKey, marks[targets?.[i]?.key ?? ""]]));
  const lastVisibleIndex = virtualItems.at(-1)?.index ?? -1;
  const focusedIsMounted = interaction.focusedIndex >= 0
    && virtualItems.some((item) => item.index === interaction.focusedIndex);
  const activeDescendant = focusedIsMounted
    ? interaction.entryAt(interaction.focusedIndex)
    : undefined;

  // Comparison can focus an already loaded row outside the current viewport.
  useEffect(() => {
    if (interaction.source === "browse" && interaction.focusedIndex >= 0) rowVirtualizer.scrollToIndex(interaction.focusedIndex, { align: "auto" });
  }, [interaction.source, interaction.focusedIndex, rowVirtualizer]);

  useEffect(() => {
    const decision = decideListLoadMore({
      source: interaction.source,
      hasMore: interaction.hasMore,
      isLoadingMore: interaction.isLoadingMore,
      loadedRowCount: interaction.loadedRowCount,
      lastVisibleIndex,
      scrollTop: scrollRef.current?.scrollTop ?? 0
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
    interaction.actions.loadMore,
    interaction.hasMore,
    interaction.isLoadingMore,
    interaction.loadedRowCount,
    interaction.source,
    lastVisibleIndex,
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

    const navigationKey = ["ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(event.key);
    if (navigationKey) {
      event.preventDefault();
      const nextIndex = nextNavigationIndex(event.key, interaction.focusedIndex, interaction.loadedRowCount, scrollRef.current, rowHeight);
      const entry = interaction.entryAt(nextIndex);
      if (!entry) return;
      if (event.shiftKey) selectInteractionEntry(interaction, entry, nextIndex, "range");
      else focusInteractionEntry(interaction, entry, nextIndex);
      rowVirtualizer.scrollToIndex(nextIndex, {
        align: event.key === "PageUp" || event.key === "PageDown" ? "start" : "auto"
      });
      return;
    }

    if (event.key === "Enter") {
      const index = interaction.focusedIndex >= 0 ? interaction.focusedIndex : 0;
      const entry = interaction.entryAt(index);
      if (entry !== undefined && onEnter) {
        event.preventDefault();
        void onEnter(entry, scrollRef.current ?? document.body);
      }
      return;
    }

    if (event.key === " " || event.key === "Space") {
      if (event.repeat || interaction.focusedIndex < 0) return;
      const index = interaction.focusedIndex;
      const entry = interaction.entryAt(index);
      const handled = entry !== undefined && onPreview?.(entry, scrollRef.current ?? document.body, event) === true;
      if (handled) event.preventDefault();
    }
  }

  const rawColumns = listColumnSet(containerWidth);
  const showType = !pane?.wideMultiPane && rawColumns.showType;
  const showModified = pane?.wideMultiPane ? (containerWidth <= 0 || containerWidth >= 380) : rawColumns.showModified;
  const showSize = rawColumns.showSize;
  const columns: { field: BrowseSortSpec["field"]; label: string; widthIndex: number }[] = [
    ...(showType ? [{ field: "type" as const, label: t("fileListTypeColumn"), widthIndex: 1 }] : []),
    ...(showModified ? [{ field: "modified" as const, label: t("fileModified"), widthIndex: 2 }] : []),
    ...(showSize ? [{ field: "size" as const, label: t("fileSize"), widthIndex: 3 }] : [])
  ];
  const nameMinWidth = listNameMinWidth(containerWidth);
  const budget = rowSpace.width - CHECKBOX_COLUMN_WIDTH - rowSpace.gap * (columns.length + 1);
  const widths = fitListWidths(columnWidths, columns.map(c => c.widthIndex), budget, nameMinWidth);
  const columnsStyle = [
    `${CHECKBOX_COLUMN_WIDTH}px`, "minmax(0, 1fr)",
    ...columns.map(column => `${widths[column.widthIndex]}px`)
  ].join(" ");

  // Header selection state asks the source about each loaded entry instead of
  // comparing counts. A whole-query selection can still exclude individual
  // files, so "N >= loaded" would wrongly tick the box for a page that has an
  // unselected row in it.
  const loadedSelection = useMemo(() => loadedSelectionState(interaction), [interaction]);
  const plainSelection = useContext(PlainSelectionContext);
  const allLoadedSelected = !plainSelection && loadedSelection.all;
  const someSelected = !plainSelection && loadedSelection.some;
  const selectAllLabel = interaction.capabilities.selectAll === "all_matching"
    ? t("statusSelectAllMatching").replace("{count}", interaction.rowCount.toLocaleString(language))
    : t("statusSelectAllLoaded").replace("{count}", interaction.loadedRowCount.toLocaleString(language));
  function saveWidths(next: number[]) {
    setColumnWidths(next);
    try { window.localStorage.setItem("fylura.files.listColumnWidths", JSON.stringify(next)); } catch { /* Session only. */ }
  }

  function separator(label: string, left: number) {
    const tracks = [0, ...columns.map(column => column.widthIndex)];
    const limits = listDivider(widths, tracks, left, nameMinWidth);
    const { lower, upper } = limits;
    const move = (delta: number) => {
      const next = limits.move(delta);
      if (next === widths) return columnWidths;
      next[0] = columnWidths[0]!;
      return next;
    };
    const cancel = () => {
      if (resizeRef.current) setColumnWidths(resizeRef.current.original);
      resizeRef.current = null;
    };
    return <span role="separator" aria-orientation="vertical" aria-label={t("fileListColumnWidth").replace("{name}", label)}
      aria-valuemin={lower} aria-valuemax={upper} aria-valuenow={limits.position} tabIndex={0} className="shared-file-list-column-resize"
      onDoubleClick={() => saveWidths([...DEFAULT_LIST_COLUMN_WIDTHS])}
      onPointerDown={(event: ReactPointerEvent<HTMLSpanElement>) => {
        if (event.button !== 0 || !event.isPrimary) return;
        event.preventDefault();
        event.stopPropagation();
        event.currentTarget.focus({ preventScroll: true });
        event.currentTarget.setPointerCapture(event.pointerId);
        resizeRef.current = { startX: event.clientX, original: columnWidths, move };
      }}
      onPointerMove={event => {
        const drag = resizeRef.current;
        if (!drag || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
        setColumnWidths(drag.move(event.clientX - drag.startX));
      }}
      onPointerUp={event => {
        const drag = resizeRef.current;
        if (!drag || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
        resizeRef.current = null;
        const final = drag.move(event.clientX - drag.startX);
        if (final !== drag.original) saveWidths(final);
        else setColumnWidths(drag.original);
      }}
      onPointerCancel={cancel} onLostPointerCapture={cancel}
      onKeyDown={event => {
        if (resizeRef.current) {
          if (event.key === "Escape" && !event.nativeEvent.isComposing) {
            event.preventDefault();
            event.stopPropagation();
            cancel();
          }
          return;
        }
        if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
        event.preventDefault();
        event.stopPropagation();
        saveWidths(move(event.key === "ArrowRight" ? 16 : -16));
      }} />;
  }
  return (
    <div
      ref={shellRef}
      className={cn(
        "shared-file-list-shell",
        showType && "has-type-column",
        density === "compact" && "is-compact"
      )}
      data-list-row-height={rowHeight}
      data-multi-select={loadedSelection.selected > 1 ? "true" : "false"}
      style={{ "--shared-file-list-columns": columnsStyle } as CSSProperties}
    >
      <div className="shared-file-list-header" role="group" aria-label={t("u3Sort")}>
        <div className="shared-file-list-header-cell shared-file-list-select-cell">
          <SelectAllCheckbox
            checked={allLoadedSelected}
            indeterminate={someSelected}
            label={selectAllLabel}
            onChange={(next) => {
              if (next) interaction.actions.selectAll();
              else interaction.actions.clearSelection();
            }}
          />
        </div>
        <div className="shared-file-list-header-cell">
          {onSort ? <button type="button" data-browse-sort-column="name"
            aria-pressed={sort?.field === "name"}
            aria-label={sort?.field === "name" ? `${t("fileName")}, ${sort.direction === "asc" ? t("u3Asc") : t("u3Desc")}` : t("fileName")}
            onClick={() => onSort("name")}>
            {t("fileName")}{sort?.field === "name" ? <span aria-hidden="true">{sort.direction === "asc" ? " ↑" : " ↓"}</span> : null}
          </button> : <span>{t("fileName")}</span>}
          {columns.length > 0 ? separator(t("fileName"), 0) : null}
        </div>
        {columns.map(({ field, label, widthIndex }, index) => (
          <div key={field} className="shared-file-list-header-cell" data-column={field}>
            {onSort ? <button type="button" data-browse-sort-column={field}
              className={field === "size" ? "shared-file-list-size-heading" : undefined}
              aria-pressed={sort?.field === field}
              aria-label={sort?.field === field ? `${label}, ${sort.direction === "asc" ? t("u3Asc") : t("u3Desc")}` : label}
              onClick={() => onSort(field)}>
              {label}{sort?.field === field ? <span aria-hidden="true">{sort.direction === "asc" ? " ↑" : " ↓"}</span> : null}
            </button> : <span className={field === "size" ? "shared-file-list-size-heading" : undefined}>{label}</span>}
            {index < columns.length - 1 ? separator(label, widthIndex) : null}
          </div>
        ))}
      </div>
      <div
        ref={scrollRef}
        className="shared-file-list"
        role="listbox"
        tabIndex={0}
        aria-label={ariaLabel}
        aria-multiselectable="true"
        aria-busy={interaction.isLoadingMore}
        aria-activedescendant={activeDescendant === undefined ? undefined : rowDomId(activeDescendant, pane?.id)}
        data-shared-file-list="true"
        data-shared-file-list-source={interaction.source}
        data-file-library-scroll-owner="tanstack-virtualizer"
        data-file-library-logical-count={interaction.rowCount}
        data-file-library-has-more={interaction.hasMore ? "true" : "false"}
        data-browse-list={interaction.source === "browse" ? "true" : undefined}
        data-browse-logical-count={interaction.source === "browse" ? interaction.rowCount : undefined}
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
          <div className="shared-file-list-empty">{emptyLabel ?? t("browseUnknownValue")}</div>
        ) : (
          <div className={virtualSpacer} style={{ height: `${rowVirtualizer.getTotalSize()}px` }}>
            {virtualItems.map((virtualRow) => {
              const entry = interaction.entryAt(virtualRow.index);
              if (entry === undefined) {
                return <div key={`unloaded-${virtualRow.index}`} className="shared-file-list-row shared-file-list-row-unloaded" style={rowStyle(virtualRow.start, virtualRow.size)} aria-hidden="true" />;
              }
              return (
                <SharedFileRow
                  key={entry.renderKey}
                  mark={rowMarks.get(entry.renderKey)}
                  entry={entry}
                  showType={showType}
                  showModified={showModified}
                  showSize={showSize}
                  index={virtualRow.index}
                  selected={isInteractionEntrySelected(interaction, entry)}
                  focused={isInteractionEntryFocused(interaction, entry)}
                  language={language}
                  t={t}
                  style={rowStyle(virtualRow.start, virtualRow.size)}
                  onEntryClick={(event) => {
                    const intent = entryClickIntent(entry, event);
                    if (!intent) return;
                    scrollRef.current?.focus({ preventScroll: true });
                    if (intent === "activate") void onActivate?.(entry, event.currentTarget);
                    else selectInteractionEntry(interaction, entry, virtualRow.index, intent);
                  }}
                  onContextMenu={(event) => onContextMenu?.(event, entry, virtualRow.index)}
                  onActivate={() => {
                    if (onActivate) void onActivate(entry, scrollRef.current ?? document.body);
                  }}
                />
              );
            })}
          </div>
        )}
      </div>
      {interaction.hasMore ? (
        <button
          className={cn(buttonSecondary, "shared-file-list-load-more")}
          type="button"
          disabled={interaction.isLoadingMore}
          onClick={() => void interaction.actions.loadMore()}
        >
          {interaction.isLoadingMore
            ? loadingMoreLabel ?? t("browseEnumerationLoadingMore")
            : loadMoreLabel ?? t("browseLoadMore")}
        </button>
      ) : loadedAllLabel && interaction.loadedRowCount > 0 ? (
        <p className="shared-file-list-loaded-all">{loadedAllLabel}</p>
      ) : null}
    </div>
  );
}

const SharedFileRow = memo(function SharedFileRow({
  mark,
  entry,
  showType,
  showModified,
  showSize,
  index,
  selected,
  focused,
  language,
  t,
  style,
  onEntryClick,
  onContextMenu,
  onActivate
}: {
  mark?: BrowsePersonalMark;
  entry: PresentationEntry;
  showType: boolean;
  showModified: boolean;
  showSize: boolean;
  index: number;
  selected: boolean;
  focused: boolean;
  language: Language;
  t: Translator;
  style: React.CSSProperties;
  onEntryClick: (event: MouseEvent<HTMLDivElement>) => void;
  onContextMenu: (event: MouseEvent<HTMLDivElement>) => void;
  onActivate: () => void;
}) {
  const pane = usePane();
  const isDirectory = entry.entryKind === "directory";
  const kindLabel = isDirectory ? t("browseFolder") : t("browseFile");
  const missingLabel = entry.source === "library" && entry.availability === "missing"
    ? t("libraryFileNotFound")
    : undefined;
  const kindToken = fileKindToken(entry, isDirectory);
  // Browse rows share one parent, already visible in the address bar.
  // Keep availability and cloud status visible even in compact layouts.
  const details = [
    missingLabel,
    entry.source === "library" ? entry.typeHint : undefined,
    entry.materialization === undefined || entry.source === "browse" && entry.materialization === "unknown"
      ? undefined : materializationLabel(entry.materialization, t)
  ].filter(Boolean).join(" · ");

  return (
    <div
      id={rowDomId(entry, pane?.id)}
      className={cn(
        "shared-file-list-row",
        selected && "is-selected",
        focused && "is-focused",
        missingLabel && "is-missing"
      )}
      style={style}
      data-file-entry-kind={entry.entryKind}
      data-file-entry-name={entry.displayName}
      role="option"
      tabIndex={-1}
      aria-selected={selected}
      aria-label={`${entry.displayName}, ${kindLabel}${missingLabel ? `, ${missingLabel}` : ""}${mark?.alias ? `, ${t("inspectorAlias")} ${mark.alias}` : ""}`}
      data-virtual-row-index={index}
      data-library-row={entry.source === "library" ? entry.entryRef.fileId : undefined}
      data-library-availability={entry.source === "library" ? entry.availability : undefined}
      aria-description={entry.source === "browse" && details ? details : undefined}
      data-browse-entry={entry.source === "browse" ? "true" : undefined}
      data-browse-session-id={entry.source === "browse" ? entry.entryRef.browseSessionId : undefined}
      data-browse-entry-id={entry.source === "browse" ? entry.entryRef.entryId : undefined}
      data-browse-entry-kind={entry.source === "browse" ? entry.entryKind : undefined}
      onClick={onEntryClick}
      onDoubleClick={onEntryClick}
      onContextMenu={onContextMenu}
    >
      <FileSelectionToggle selected={selected} />
      <span className="shared-file-list-name">
        <span className="shared-file-list-icon" aria-hidden="true" data-file-kind={kindToken}>
          {renderFileKindIcon(kindToken, isDirectory)}
          {missingLabel ? <AlertTriangle className="shared-file-list-warning-icon" size={13} /> : null}
        </span>
        <span className="shared-file-list-name-copy">
          <span className="zc-list-name-inline">
            <strong data-entry-name title={entry.displayName}>{entry.displayName}</strong>
            {mark?.alias && <bdi className="max-w-[35%] shrink-0 truncate text-xs text-[var(--zc-text-secondary)]"
              title={mark.alias}>{t("inspectorAlias")} · {mark.alias}</bdi>}
            {entry.source === "browse" && details ? (
              <span className="max-w-[45%] shrink-0 truncate text-[11px] text-[var(--zc-text-secondary)]" title={details}>{details}</span>
            ) : null}
            {(() => {
              if (!mark) return null;
              const tags = mark.tagIds.length > 0 ? getAllBrowseTags().filter((tg) => mark.tagIds.includes(tg.id)) : [];
              return (
                <>
                  {mark.starred ? <Star size={11} className="zc-inline-star" fill="currentColor" aria-hidden="true" /> : null}
                  {tags.map((tg) => <i key={tg.id} className="zc-inline-tag-dot" style={{ backgroundColor: tg.color }} aria-hidden="true" />)}
                  {mark.note.trim() ? <span className="zc-inline-note-pill">{t("inspectorInlineNoteBadge")}</span> : null}
                </>
              );
            })()}
          </span>
          {entry.source === "library" && details ? <span className={cn(missingLabel && "shared-file-list-warning")} title={details}>{details}</span> : null}
        </span>
      </span>
      {showType ? <span className="shared-file-list-kind">{isDirectory ? kindLabel : entryTypeLabel(entry, kindLabel, t)}</span> : null}
      {showModified ? <time className="shared-file-list-modified" dateTime={entry.modifiedAt === undefined ? undefined : String(entry.modifiedAt)}>
        {entry.modifiedAt === undefined ? "—" : formatRelativeDate(String(entry.modifiedAt), language)}
      </time> : null}
      {showSize ? <span className="shared-file-list-size">
        {entry.size === undefined ? "—" : formatBytesCompact(entry.size)}
      </span> : null}
      {entry.source === "browse" && isDirectory ? (
        <button
          className="shared-file-list-open-folder"
          type="button"
          onDoubleClick={(event) => event.stopPropagation()}
          aria-label={`${t("browseOpenFolder")}: ${entry.displayName}`}
          onClick={(event) => {
            event.stopPropagation();
            if (event.detail <= 1) onActivate();
          }}
        >
          <FolderOpen size={15} aria-hidden="true" />
        </button>
      ) : null}
    </div>
  );
});

function selectInteractionEntry(
  interaction: PresentationInteractionProjection,
  entry: PresentationEntry,
  index: number,
  intent: PresentationSelectionIntent
) {
  if (interaction.source === "library" && entry.source === "library") {
    interaction.actions.select(entry, index, intent);
  } else if (interaction.source === "browse" && entry.source === "browse") {
    interaction.actions.select(entry, index, intent);
  }
}

function focusInteractionEntry(
  interaction: PresentationInteractionProjection,
  entry: PresentationEntry,
  index: number
) {
  if (interaction.source === "library" && entry.source === "library") {
    interaction.actions.focus(entry, index);
  } else if (interaction.source === "browse" && entry.source === "browse") {
    interaction.actions.focus(entry, index);
  }
}

function isInteractionEntrySelected(
  interaction: PresentationInteractionProjection,
  entry: PresentationEntry
) {
  if (interaction.source === "library" && entry.source === "library") return interaction.isSelected(entry);
  if (interaction.source === "browse" && entry.source === "browse") return interaction.isSelected(entry);
  return false;
}

function isInteractionEntryFocused(
  interaction: PresentationInteractionProjection,
  entry: PresentationEntry
) {
  if (interaction.source === "library" && entry.source === "library") return interaction.isFocused(entry);
  if (interaction.source === "browse" && entry.source === "browse") return interaction.isFocused(entry);
  return false;
}

export function nextNavigationIndex(
  key: string,
  focusedIndex: number,
  loadedRowCount: number,
  scrollElement: HTMLElement | null,
  rowHeight: number = ROW_HEIGHT_DEFAULT
) {
  if (loadedRowCount === 0) return -1;
  const page = Math.max(1, Math.floor((scrollElement?.clientHeight ?? rowHeight * 8) / rowHeight) - 1);
  if (focusedIndex < 0) {
    switch (key) {
      case "ArrowDown":
      case "ArrowUp":
      case "Home":
      case "PageUp":
        return 0;
      case "End":
        return loadedRowCount - 1;
      case "PageDown":
        return Math.min(loadedRowCount - 1, page);
      default:
        return 0;
    }
  }

  const nextIndex = key === "ArrowUp"
    ? focusedIndex - 1
    : key === "ArrowDown"
      ? focusedIndex + 1
      : key === "PageUp"
        ? focusedIndex - page
        : key === "PageDown"
          ? focusedIndex + page
          : key === "Home"
            ? 0
            : key === "End"
              ? loadedRowCount - 1
              : focusedIndex;
  return Math.max(0, Math.min(loadedRowCount - 1, nextIndex));
}

function rowStyle(start: number, size: number): React.CSSProperties {
  return { height: `${size}px`, transform: `translateY(${start}px)` };
}

function rowDomId(entry: PresentationEntry, paneId?: string) {
  const prefix = paneId ? `${paneId}-` : "";
  return entry.source === "library"
    ? `${prefix}library-row-${entry.entryRef.fileId}`
    : `${prefix}browse-row-${entry.entryRef.entryId}`;
}

/**
 * The checkbox is a visual affordance inside an ARIA option row. The row keeps
 * the accessible contract (`aria-selected`) and the toggle intent, so screen
 * readers never meet a nested interactive control.
 */
function SelectAllCheckbox({
  checked,
  indeterminate,
  label,
  onChange
}: {
  checked: boolean;
  indeterminate: boolean;
  label: string;
  onChange: (next: boolean) => void;
}) {
  const ref = useRef<HTMLInputElement | null>(null);
  useEffect(() => {
    if (ref.current) ref.current.indeterminate = indeterminate;
  }, [indeterminate]);
  return (
    <input
      ref={ref}
      type="checkbox"
      className="shared-file-list-select-all"
      checked={checked}
      aria-label={label}
      title={label}
      onChange={(event) => onChange(event.currentTarget.checked)}
    />
  );
}

export function formatBrowseParentSubtitle(rawPath: string | undefined): string | undefined {
  if (!rawPath) return undefined;
  const normalized = displayPathWithoutNamespace(rawPath).replace(/\\/g, "/").replace(/^[A-Za-z]:/, "").replace(/^\/+/, "");
  let parts = normalized.split("/").filter(Boolean);
  if (parts.length > 2 && /^(users|home)$/i.test(parts[0] ?? "")) {
    parts = parts.slice(2);
  } else if (parts.length > 2 && /^u3$/i.test(parts[0] ?? "") && /^finder$/i.test(parts[1] ?? "")) {
    parts = parts.slice(2);
  }
  return parts.length > 0 ? parts.join(" / ") : displayPathWithoutNamespace(rawPath);
}

function renderFileKindIcon(kindToken: string, isDirectory: boolean) {
  if (isDirectory || kindToken === "folder") return <Folder size={16} />;
  switch (kindToken) {
    case "zip": return <Package size={16} />;
    case "sheet": return <FileSpreadsheet size={16} />;
    case "deck": return <Presentation size={16} />;
    case "img": return <Image size={16} />;
    case "video": return <Film size={16} />;
    case "audio": return <Music size={16} />;
    case "code": return <FileCode size={16} />;
    default: return <FileText size={16} />;
  }
}

function materializationLabel(
  state: NonNullable<LibraryPresentationEntry["materialization"] | BrowsePresentationEntry["materialization"]>,
  t: Translator
) {
  switch (state) {
    case "metadata_only": return t("browseMaterializationMetadata");
    case "remote_placeholder": return t("browseMaterializationRemote");
    case "hydrating": return t("browseMaterializationHydrating");
    case "unavailable": return t("browseMaterializationUnavailable");
    case "unknown": return t("browseMaterializationUnknown");
    default: return undefined;
  }
}
