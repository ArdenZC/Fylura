export type PageSize = { width: number; height: number };
export type PdfScaleMode = "fit-width" | "fit-page" | "manual";

// Match the page margin and vertical padding in zenFloatingQuickPreview.css.
const GAP = 14;
const PADDING = 32;
const ESTIMATE = 760;
// Stay below browser layout limits. Only the distant scroll range is
// compressed, never the size or spacing of the mounted pages.
const MAX_HEIGHT = 16_000_000;

export function pdfFitScale(page: PageSize, bounds: PageSize, mode: "fit-width" | "fit-page") {
  if (page.width <= 0 || page.height <= 0 || !bounds.width || !bounds.height) return 1;
  const width = Math.max(1, bounds.width - 16) / page.width;
  const height = Math.max(1, bounds.height - PADDING) / page.height;
  // Wide landscape sheets may require less than the manual zoom minimum.
  return Math.min(3, width, mode === "fit-page" ? height : Infinity);
}

// A sparse Fenwick tree stores differences from the estimate. No array,
// page request or observer is allocated for the unvisited part of a PDF.
export class PdfPageWindow {
  private sizes = new Map<number, PageSize>();
  private changes = new Map<number, number>();
  private mode: PdfScaleMode = "fit-width";
  private zoom = 1;
  private bounds = { width: 0, height: 0 };
  estimate = ESTIMATE;

  constructor(private readonly count: number) {}

  size(page: number) {
    return this.sizes.get(page);
  }

  private height(size?: PageSize) {
    if (!size) return this.estimate;
    const scale = this.mode === "manual" ? this.zoom : pdfFitScale(size, this.bounds, this.mode);
    return size.height * scale;
  }

  private adjust(page: number, delta: number) {
    if (!delta) return;
    for (let i = page; i <= this.count; i += i & -i) {
      this.changes.set(i, (this.changes.get(i) ?? 0) + delta);
    }
  }

  measure(page: number, size: PageSize) {
    this.adjust(page, this.height(size) - this.height(this.sizes.get(page)));
    this.sizes.set(page, size);
  }

  resize(bounds: PageSize, mode: PdfScaleMode, zoom: number) {
    this.bounds = bounds;
    this.mode = mode;
    this.zoom = zoom;
    this.estimate = mode === "manual" ? ESTIMATE * zoom
      : mode === "fit-page" ? Math.max(1, Math.min(ESTIMATE, bounds.height - PADDING)) : ESTIMATE;
    this.changes.clear();
    for (const [page, size] of this.sizes) this.adjust(page, this.height(size) - this.estimate);
  }

  private top(page: number) {
    let result = (page - 1) * (this.estimate + GAP);
    for (let i = page - 1; i > 0; i -= i & -i) result += this.changes.get(i) ?? 0;
    return result;
  }

  private pageAt(offset: number) {
    let page = 0;
    for (let step = 2 ** Math.floor(Math.log2(this.count)); step >= 1; step /= 2) {
      const next = page + step;
      if (next >= this.count) continue;
      const span = step * (this.estimate + GAP) + (this.changes.get(next) ?? 0);
      if (span <= offset) {
        offset -= span;
        page = next;
      }
    }
    return page + 1;
  }

  private range() {
    const total = this.top(this.count + 1);
    const height = Math.min(total, MAX_HEIGHT);
    const viewport = Math.max(0, this.bounds.height - PADDING);
    const max = Math.max(0, height - viewport);
    return { height, max, ratio: max ? (total - viewport) / max : 1 };
  }

  // Capture the page and position inside it before replacing estimates or
  // changing scale. Using a fraction of the whole document loses this anchor
  // when a landscape page and a portrait page scale differently.
  reflow(scrollTop: number, change: () => void) {
    const old = this.range();
    const y = Math.min(old.max, Math.max(0, scrollTop)) * old.ratio;
    const page = this.pageAt(y);
    const local = y - this.top(page);
    const height = this.height(this.sizes.get(page));
    change();
    const next = this.range();
    if (old.max && scrollTop >= old.max - 0.5) return next.max;
    const resized = this.height(this.sizes.get(page));
    const offset = local <= height ? local * resized / height : resized + local - height;
    return Math.min(next.max, Math.max(0, (this.top(page) + offset) / next.ratio));
  }

  view(scrollTop: number) {
    const { height, max, ratio } = this.range();
    const physical = Math.min(max, Math.max(0, scrollTop));
    const y = physical * ratio;
    const current = this.pageAt(y + GAP);
    const first = Math.max(1, current - 2);
    const last = Math.min(this.count, this.pageAt(y + this.bounds.height) + 2);
    return { first, last, current, height, before: this.top(first) - (y - physical) };
  }
}
