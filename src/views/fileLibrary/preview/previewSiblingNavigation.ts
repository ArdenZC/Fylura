import type { PreviewSourceProjection } from "./previewSource";

export type PreviewSiblingDirection = "previous" | "next";

/**
 * A bounded navigation projection supplied by the current source owner.
 *
 * The projection contains only the current loaded neighborhood and owner
 * callbacks. It never stores a Query V2 result, Browse page or hidden Preview
 * selection, so a generation change can fail closed without retaining stale
 * collection data.
 */
export interface PreviewSiblingNavigationProjection {
  readonly source: PreviewSourceProjection["source"];
  readonly generation: string;
  readonly currentKey: string;
  readonly currentIndex: number;
  readonly loadedCount: number;
  readonly partial?: boolean;
  readonly hasMore: boolean;
  /** Read-only lookup. Never changes focus, extends a selection or fetches another page. */
  readonly neighbor?: (direction: PreviewSiblingDirection) => PreviewSourceProjection | null;
  readonly move: (direction: PreviewSiblingDirection) => boolean | Promise<boolean>;
}

export interface PreviewSiblingNavigationState {
  readonly source: PreviewSourceProjection["source"];
  readonly generation: string;
  readonly currentKey: string;
  readonly currentIndex: number;
  readonly loadedCount: number;
  readonly hasMore: boolean;
  readonly previousAvailable: boolean;
  readonly nextAvailable: boolean;
}

export function createPreviewSiblingNavigation(
  projection: Omit<PreviewSiblingNavigationProjection, "currentIndex" | "loadedCount" | "hasMore"> & {
    readonly currentIndex: number;
    readonly loadedCount: number;
    readonly hasMore: boolean;
  }
): PreviewSiblingNavigationProjection {
  return projection;
}

export function previewSiblingNavigationState(
  projection: PreviewSiblingNavigationProjection | null,
  source: PreviewSourceProjection | null
): PreviewSiblingNavigationState | null {
  if (projection === null || source === null) return null;
  if (projection.source !== source.source
    || projection.generation !== source.generation
    || projection.currentKey !== source.key
    || projection.currentIndex < 0
    || projection.currentIndex >= projection.loadedCount) {
    return null;
  }

  return {
    source: projection.source,
    generation: projection.generation,
    currentKey: projection.currentKey,
    currentIndex: projection.currentIndex,
    loadedCount: projection.loadedCount,
    hasMore: projection.hasMore || Boolean(projection.partial),
    previousAvailable: projection.currentIndex > 0,
    nextAvailable: projection.currentIndex + 1 < projection.loadedCount || projection.hasMore
  };
}

const readingAreas = [
  ".zc-preview-reader-body", ".zc-preview-pdf-scroll", ".zc-preview-image-stage", ".zc-preview-sheet",
  ".zc-office-page", ".zc-preview-table-scroll", ".zc-page-paper", ".zc-page-scroll",
  ".zc-preview-safe-html-root :is(pre, table)", ".zc-quick-preview-content"
].join(", ");

/** Reading controls own their keys. A zoomed image or a wide sheet can pan horizontally. */
export function previewArrowDirection(event: KeyboardEvent): PreviewSiblingDirection | null {
  if (event.defaultPrevented || event.isComposing || event.keyCode === 229
    || event.altKey || event.shiftKey || event.ctrlKey || event.metaKey) return null;
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return null;
  const target = event.target;
  if (!(target instanceof Element) || target.closest(
    "input, textarea, select, [contenteditable]:not([contenteditable=false]), [role=textbox], [role=slider], [role=menu], [role=tablist], audio, video, [data-preview-editing=true]"
  )) return null;
  const surface = target.closest("[data-preview-card]");
  if (surface?.querySelector("[data-preview-editing=true]")) return null;
  // A nested reader can fit while its Office or HTML page still needs to pan.
  for (let area: Element | null = target; area && area !== surface; area = area.parentElement) {
    if (area.matches(readingAreas) && area.scrollWidth > area.clientWidth + 1) return null;
  }
  return event.key === "ArrowLeft" ? "previous" : "next";
}
