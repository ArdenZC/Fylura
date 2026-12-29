import { OpenCurrentPreview } from "../PreviewOpenExternal";
import { usePreviewPinch } from "../usePreviewPinch";
import { LoaderCircle, Minus, Plus, RotateCcw } from "lucide-react";
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type CSSProperties,
  type RefObject
} from "react";
import type { PreviewAssetRequestHandler, PreviewPdfRangeTransport } from "./pdfRangeTransport";
import { PdfPageWindow, pdfFitScale, type PageSize, type PdfScaleMode } from "./pdfPageWindow";
import pdfWorkerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import type {
  PDFDocumentLoadingTask,
  PDFDocumentProxy,
  PDFPageProxy
} from "pdfjs-dist";
import { useI18nContext } from "../../../../contexts/AppContexts";
import type {
  PreviewAssetRequest,
  PreviewRepresentation,
  PreviewRepresentationEnvelope,
  PreviewSnapshot
} from "../../../../types/fileWorkspace";
import type { PreviewSourceProjection } from "../previewSource";
import type {
  PreviewExperienceState,
  PreviewImagePresentationState
} from "../previewExperienceController";

export { pdfFitScale };

type PdfRepresentation = Extract<PreviewRepresentation, { family: "pdf" }>;

export type PdfPreviewPresentationHandler = (
  requestKey: string,
  state: PreviewImagePresentationState
) => void;

const PDF_NEARBY_ROOT_MARGIN = "800px 0px";

function pageVisibility(scrollRef: RefObject<HTMLDivElement | null>) {
  const listeners = new Map<Element, (near: boolean) => void>();
  let observer: IntersectionObserver | undefined;
  return (element: HTMLElement, notify: (near: boolean) => void) => {
    // The window itself bounds the fallback when IntersectionObserver is absent.
    if (typeof IntersectionObserver !== "function") {
      notify(true);
      return;
    }
    observer ??= new IntersectionObserver(entries => {
      for (const entry of entries) listeners.get(entry.target)?.(entry.isIntersecting);
    }, { root: scrollRef.current, rootMargin: PDF_NEARBY_ROOT_MARGIN });
    listeners.set(element, notify);
    observer.observe(element);
    return () => {
      listeners.delete(element);
      observer?.unobserve(element);
      if (!listeners.size) observer?.disconnect();
    };
  };
}

export function pdfPageNumbers(totalPages: number, first = 1, last = totalPages): number[] {
  if (!Number.isSafeInteger(totalPages) || totalPages <= 0) return [];
  return Array.from({ length: Math.min(last, totalPages) - first + 1 }, (_, index) => first + index);
}

type PdfStatus = "loading" | "ready" | "failed" | "corrupt" | "encrypted" | "cancelled" | "stale";

export function previewPdfRequestKey(
  snapshot: PreviewSnapshot | null,
  source: PreviewSourceProjection | null,
  representation: PdfRepresentation | null
) {
  if (snapshot === null || source === null || representation === null) return null;
  const envelope = snapshot.representation;
  if (envelope === undefined) return null;
  return [
    snapshot.previewId,
    snapshot.sessionId,
    snapshot.requestId,
    source.key,
    snapshot.sourceVersion ?? envelope.sourceVersion,
    representation.assetToken,
    representation.mediaType,
    representation.lengthBytes
  ].join("\u001f");
}

// A window can cross displays without changing its CSS viewport. Subscribe
// once for the whole preview, never once per page or animation frame.
export function watchPdfResolution(notify: () => void) {
  if (!window.matchMedia) return () => {};
  let media: MediaQueryList;
  const listen = () => {
    media = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
    media.addEventListener("change", changed);
  };
  const changed = () => {
    media.removeEventListener("change", changed);
    listen();
    notify();
  };
  listen();
  return () => media.removeEventListener("change", changed);
}

const pdfPixelRatio = () => Math.min(2, Math.max(1, window.devicePixelRatio || 1));

export function PdfPreviewRenderer({
  representation,
  envelope,
  snapshot,
  source,
  t,
  requestPreviewAsset,
  onPdfPresentationState
}: {
  representation: PdfRepresentation;
  envelope: PreviewRepresentationEnvelope;
  snapshot: PreviewSnapshot;
  source: NonNullable<PreviewExperienceState["source"]>;
  t: ReturnType<typeof useI18nContext>["t"];
  requestPreviewAsset?: PreviewAssetRequestHandler;
  onPdfPresentationState?: PdfPreviewPresentationHandler;
}) {
  const sourceVersion = snapshot.sourceVersion ?? envelope.sourceVersion;
  const requestKey = previewPdfRequestKey(snapshot, source, representation);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [status, setStatus] = useState<PdfStatus>("loading");
  const [documentProxy, setDocumentProxy] = useState<PDFDocumentProxy | null>(null);
  const [activePaint, setActivePaint] = useState<"ready" | "failed" | null>(null);
  const [nearbyFailures, setNearbyFailures] = useState(0);
  // One capability-checked action for the document even if several pages
  // cannot be drawn. Do not replace its other, readable pages.
  const reportPageFailure = useCallback(() => {
    setNearbyFailures(n => n + 1);
    return () => setNearbyFailures(n => n - 1);
  }, []);
  const [scaleMode, setScaleMode] = useState<PdfScaleMode>("fit-width");
  const [zoom, setZoom] = useState(1);
  const [fitScale, setFitScale] = useState<number | null>(null);
  const displayedScale = scaleMode === "manual" ? zoom : fitScale;
  const [totalPages, setTotalPages] = useState(0);

  useEffect(() => {
    let active = true;
    let terminalStatus: Exclude<PdfStatus, "loading" | "ready" | "stale"> | null = null;
    let loadingTask: PDFDocumentLoadingTask | null = null;
    let rangeTransport: PreviewPdfRangeTransport | null = null;
    setStatus("loading");
    setActivePaint(null);
    setDocumentProxy(null);
    setScaleMode("fit-width");
    setFitScale(null);
    setZoom(1);
    setTotalPages(0);

    // PDFDocumentProxy.destroy delegates to this same task. Release it once,
    // including when loading fails while the terminal UI stays mounted.
    const releaseTask = () => {
      rangeTransport?.abort();
      rangeTransport = null;
      void loadingTask?.destroy().catch(() => undefined);
      loadingTask = null;
    };

    const settleTerminal = (next: Exclude<PdfStatus, "loading" | "ready" | "stale">) => {
      if (!active || terminalStatus !== null) return;
      terminalStatus = next;
      releaseTask();
      setDocumentProxy(null);
      setStatus(next);
    };

    if (requestKey === null || requestPreviewAsset === undefined || !Number.isSafeInteger(representation.lengthBytes)) {
      settleTerminal("failed");
      return () => {
        active = false;
      };
    }

    const request: Omit<PreviewAssetRequest, "offsetBytes" | "maxBytes"> = {
      previewId: snapshot.previewId,
      requestId: snapshot.requestId,
      sourceVersion,
      assetToken: representation.assetToken
    };

    void (async () => {
      try {
        // The range adapter extends PDFDataRangeTransport. Keep both behind
        // the PDF request so browsing a directory never evaluates PDF.js.
        const pdfjs = await import("./pdfRangeTransport");
        const { PreviewPdfRangeTransport, PDF_RANGE_CHUNK_BYTES } = pdfjs;
        if (!active) return;
        pdfjs.GlobalWorkerOptions.workerSrc = pdfWorkerUrl;
        const transport = new PreviewPdfRangeTransport(
          representation.lengthBytes,
          request,
          requestPreviewAsset,
          source.displayName
        );
        rangeTransport = transport;
        const documentInit = {
          range: transport,
          length: representation.lengthBytes,
          rangeChunkSize: PDF_RANGE_CHUNK_BYTES,
          useWorkerFetch: false,
          disableStream: true,
          disableAutoFetch: true,
          enableScripting: false,
          isEvalSupported: false
        } as Parameters<typeof pdfjs.getDocument>[0] & { enableScripting: false };
        loadingTask = pdfjs.getDocument(documentInit);
        const task = loadingTask;
        transport.setErrorHandler(() => {
          settleTerminal("failed");
        });
        // PDF.js exposes the password callback on the loading task. Keeping it
        // out of getDocument's init object avoids a version-dependent no-op.
        task.onPassword = (_setPassword: (password: string) => void, _reason: number) => {
          settleTerminal("encrypted");
        };
        const loadedDocument = await task.promise;
        if (!active || terminalStatus !== null) return;
        const count = loadedDocument.numPages;
        if (!Number.isSafeInteger(count) || count < 1 || count > 0x7fffffff) {
          settleTerminal("corrupt");
          return;
        }
        setTotalPages(count);
        setDocumentProxy(loadedDocument);
        setStatus("ready");
      } catch (error: unknown) {
        if (!active || terminalStatus !== null) return;
        const name = error instanceof Error ? error.name : "";
        if (name === "PasswordException" || name === "PasswordResponses") {
          settleTerminal("encrypted");
        } else if (name === "InvalidPDFException" || name === "MissingPDFException") {
          settleTerminal("corrupt");
        } else if (name === "AbortException") {
          settleTerminal("cancelled");
        } else {
          settleTerminal("failed");
        }
      }
    })();

    return () => {
      active = false;
      releaseTask();
      if (terminalStatus === null) setStatus("stale");
    };
  }, [representation.assetToken, representation.lengthBytes, representation.mediaType, requestKey, requestPreviewAsset, snapshot.previewId, snapshot.requestId, source.displayName, sourceVersion]);

  useEffect(() => {
    if (requestKey === null || onPdfPresentationState === undefined) return;
    const state: PreviewImagePresentationState = status === "ready" && documentProxy !== null
      ? activePaint ?? "loading"
      : status === "failed" || status === "corrupt" || status === "encrypted" || status === "cancelled"
        ? "failed"
        : "loading";
    onPdfPresentationState(requestKey, state);
  }, [documentProxy, activePaint, onPdfPresentationState, requestKey, status]);

  const pixelRatio = useSyncExternalStore(watchPdfResolution, pdfPixelRatio, () => 1);
  const layout = useMemo(() => new PdfPageWindow(totalPages), [documentProxy, totalPages]);
  const observe = useMemo(() => pageVisibility(scrollRef), [documentProxy]);
  const [view, setView] = useState(() => layout.view(0));
  const currentPage = view.current;
  const [bounds, setBounds] = useState({width: 0, height: 0});
  const pendingTop = useRef<number | null>(null);

  const updateView = useCallback((change?: () => void) => {
    const container = scrollRef.current;
    if (!container || !totalPages) return;
    const top = pendingTop.current ?? container.scrollTop;
    if (change) pendingTop.current = layout.reflow(top, change);
    const next = layout.view(pendingTop.current ?? top);
    setView(old => !change && old.first === next.first && old.last === next.last &&
      old.current === next.current && old.before === next.before && old.height === next.height ? old : next);
  }, [layout, totalPages]);

  const measurePage = useCallback((page: number, size: PageSize) => {
    const previous = layout.size(page);
    if (previous?.width !== size.width || previous.height !== size.height) {
      updateView(() => layout.measure(page, size));
    }
  }, [layout, updateView]);

  // Apply the correction only once the updated scroll extent is committed.
  useLayoutEffect(() => {
    if (scrollRef.current && pendingTop.current !== null) scrollRef.current.scrollTop = pendingTop.current;
    pendingTop.current = null;
  }, [view]);
  useLayoutEffect(() => {
    updateView(() => layout.resize(bounds, scaleMode, zoom));
  }, [layout, bounds, scaleMode, zoom, updateView]);

  useLayoutEffect(() => {
    const container = scrollRef.current;
    if (!container || status !== "ready") return;
    let frame = 0;
    const onScroll = () => {
      if (!frame) frame = requestAnimationFrame(() => { frame = 0; updateView(); });
    };
    const measure = () => {
      const width = container.clientWidth, height = container.clientHeight;
      setBounds(previous => previous.width === width && previous.height === height ? previous : {width,height});
      onScroll();
    };
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(measure) : null;
    observer?.observe(container);
    container.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", measure);
    measure();
    return () => {
      cancelAnimationFrame(frame);
      observer?.disconnect();
      container.removeEventListener("scroll", onScroll);
      window.removeEventListener("resize", measure);
    };
  }, [status, updateView]);

  usePreviewPinch(scrollRef, status === "ready" && displayedScale !== null ? requestKey : null,
    displayedScale ?? 1, Math.min(displayedScale ?? 1, 0.1), 3, value => {
      setZoom(clampScale(value));
      setScaleMode("manual");
    }, true);

  function zoomBy(delta: number) {
    if (displayedScale === null) return;
    setZoom(clampScale(Number((displayedScale + delta).toFixed(2))));
    setScaleMode("manual");
  }

  if (status !== "ready" || documentProxy === null) {
    return (
      <div
        className="zc-preview-representation zc-preview-pdf"
        data-preview-representation="pdf"
        data-preview-pdf-status={status}
        role="status"
      >
        <PdfStatusMessage status={status} t={t} />
      </div>
    );
  }

  return (
    <article
      className="zc-preview-representation zc-preview-pdf"
      data-preview-representation="pdf"
      data-preview-pdf-status={status}
      data-preview-pdf-page={currentPage}
      data-preview-pdf-pages={totalPages}
    >
      <div className="zc-preview-pdf-toolbar" role="toolbar" aria-label={t("libraryPreviewPdf")}>
        <div className="zc-preview-pdf-toolbar-group">
          <button
            type="button"
            className="zc-preview-pdf-tool"
            aria-label={t("previewPdfFitWidth")}
            data-preview-pdf-fit="width"
            aria-pressed={scaleMode === "fit-width"}
            onClick={() => setScaleMode("fit-width")}
          >
            {t("previewPdfFitWidth")}
          </button>
          <button
            type="button"
            className="zc-preview-pdf-tool"
            aria-label={t("previewPdfFitPage")}
            data-preview-pdf-fit="page"
            aria-pressed={scaleMode === "fit-page"}
            onClick={() => setScaleMode("fit-page")}
          >
            {t("previewPdfFitPage")}
          </button>
        </div>
        {nearbyFailures > 0 && <OpenCurrentPreview />}
        <div className="zc-preview-pdf-toolbar-group">
          <button type="button" className="zc-preview-pdf-icon-tool" aria-label={t("previewPdfZoomOut")} disabled={displayedScale === null || displayedScale <= 0.1} onClick={() => zoomBy(-0.1)}>
            <Minus size={14} aria-hidden="true" />
          </button>
          <span data-preview-pdf-zoom>{displayedScale === null ? "—" : `${Math.round(displayedScale * 100)}%`}</span>
          <button type="button" className="zc-preview-pdf-icon-tool" aria-label={t("previewPdfZoomIn")} disabled={displayedScale === null || displayedScale >= 3} onClick={() => zoomBy(0.1)}>
            <Plus size={14} aria-hidden="true" />
          </button>
          <button type="button" className="zc-preview-pdf-icon-tool" aria-label={t("previewPdfResetZoom")} onClick={() => { setScaleMode("fit-width"); setZoom(1); }}>
            <RotateCcw size={14} aria-hidden="true" />
          </button>
          <span className="zc-preview-pdf-page-count" data-preview-pdf-page-indicator>
            {t("previewPdfPage").replace("{page}", String(currentPage)).replace("{pages}", String(totalPages))}
          </span>
        </div>
      </div>
      <div
        ref={scrollRef}
        className="zc-preview-pdf-scroll"
        data-preview-pdf-scroll="true"
        style={{ overflowAnchor: "none" }}
        tabIndex={0}
        aria-label={t("libraryPreviewPdf")}
      >
        <div style={{ height: view.height, position: "relative", overflowY: "clip" }}>
          <div style={{ position: "absolute", top: view.before, width: "100%" }}>
            {pdfPageNumbers(totalPages, view.first, view.last).map(pageNumber => (
              <PdfPageCanvas
                key={requestKey + "-" + pageNumber}
                documentProxy={documentProxy}
                onPaint={pageNumber === currentPage ? setActivePaint : undefined}
                reportPageFailure={reportPageFailure}
                pageNumber={pageNumber}
                pixelRatio={pixelRatio}
                scaleMode={scaleMode}
                zoom={zoom}
                bounds={bounds}
                onFitScale={pageNumber === currentPage && scaleMode !== "manual" ? setFitScale : undefined}
                observe={observe}
                measurePage={measurePage}
                rememberedSize={layout.size(pageNumber)}
                estimatedHeight={layout.estimate}
                pageErrorLabel={t("previewPdfPageFailed")}
              />
            ))}
          </div>
        </div>
      </div>
    </article>
  );
}

const PdfPageCanvas = memo(function PdfPageCanvas({
  documentProxy,
  onPaint,
  reportPageFailure,
  pixelRatio,
  pageNumber,
  scaleMode,
  zoom,
  bounds,
  onFitScale,
  observe,
  measurePage,
  rememberedSize,
  estimatedHeight,
  pageErrorLabel
}: {
  documentProxy: PDFDocumentProxy;
  onPaint?: (state: "ready" | "failed") => void;
  reportPageFailure: () => () => void;
  pixelRatio: number;
  pageNumber: number;
  scaleMode: PdfScaleMode;
  zoom: number;
  bounds: {width: number; height: number};
  onFitScale?: (value: number | null) => void;
  observe: ReturnType<typeof pageVisibility>;
  measurePage: (page: number, size: PageSize) => void;
  rememberedSize?: PageSize;
  estimatedHeight: number;
  pageErrorLabel: string;
}) {
  const pageRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [page, setPage] = useState<PDFPageProxy | null>(null);
  const baseViewport = rememberedSize;
  const {width: containerWidth, height: containerHeight} = bounds;
  const [nearViewport, setNearViewport] = useState(false);
  const [failed, setFailed] = useState(false);
  const [renderState, setRenderState] = useState<"deferred" | "loading" | "rendering" | "rendered" | "failed">("deferred");
  const mountedRef = useRef(false);
  const acquired = useRef<PDFPageProxy | null>(null);
  const pageRequestRef = useRef<{
    documentProxy: PDFDocumentProxy;
    pageNumber: number;
    promise: Promise<PDFPageProxy>;
  } | null>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      // A fast jump can unmount the slot between getPage resolving and
      // React committing the page state. Release that proxy as well.
      acquired.current?.cleanup();
      acquired.current = null;
    };
  }, []);

  useEffect(() => {
    const element = pageRef.current;
    if (element) return observe(element, setNearViewport);
  }, [observe]);

  useEffect(() => {
    pageRequestRef.current = null;
    setPage(null);
    setFailed(false);
    setRenderState("deferred");
  }, [documentProxy, pageNumber]);

  useEffect(() => {
    if (!nearViewport || page !== null) return undefined;
    const existingRequest = pageRequestRef.current;
    if (
      existingRequest?.documentProxy === documentProxy
      && existingRequest.pageNumber === pageNumber
    ) return undefined;

    const promise = documentProxy.getPage(pageNumber);
    const request = { documentProxy, pageNumber, promise };
    pageRequestRef.current = request;
    setFailed(false);
    setRenderState("loading");
    void promise.then((nextPage) => {
      if (
        !mountedRef.current
        || pageRequestRef.current !== request
      ) {
        nextPage.cleanup();
        return;
      }
      try {
        const { width, height } = nextPage.getViewport({ scale: 1 });
        if (!(width > 0 && height > 0 && Number.isFinite(width * height))) throw new Error("Invalid PDF page size");
        measurePage(pageNumber, { width, height });
        acquired.current = nextPage;
        setPage(nextPage);
        setRenderState("loading");
      } catch (error) {
        nextPage.cleanup();
        throw error;
      }
    }).catch(() => {
      if (!mountedRef.current || pageRequestRef.current !== request) return;
      pageRequestRef.current = null;
      setFailed(true);
      setRenderState("failed");
    });
    // Do not cancel this request when the page briefly leaves the nearby
    // window. Continuous scrolling can move a settling page across the
    // observer boundary before PDF.js has produced its canvas.
    return undefined;
  }, [documentProxy, nearViewport, page, pageNumber, measurePage]);

  useEffect(() => {
    if (nearViewport || page === null) return;
    pageRequestRef.current = null;
    acquired.current?.cleanup();
    acquired.current = null;
    setPage(null);
    // Only retain the two natural dimensions. Resetting a tall page back
    // to the estimated height here moves every following page on scroll.
    setRenderState("deferred");
  }, [nearViewport, page]);

  const scale = !baseViewport || scaleMode === "manual"
    ? zoom
    : pdfFitScale(baseViewport, bounds, scaleMode);
  const viewport = useMemo(
    () => !nearViewport || !baseViewport || page === null ? null : page.getViewport({ scale }),
    [nearViewport, baseViewport, page, scale]
  );
  useLayoutEffect(() => {
    onFitScale?.(baseViewport && containerWidth && containerHeight ? scale : null);
  }, [baseViewport, containerWidth, containerHeight, onFitScale, scale]);

  const pageStyle: CSSProperties = {
    minWidth: baseViewport ? baseViewport.width * scale : undefined,
    minHeight: baseViewport ? baseViewport.height * scale : estimatedHeight
  };

  // A redraw belongs to this document request and page only. Keep the
  // committed bitmap visible while PDF.js draws the new scale off screen.
  useLayoutEffect(() => {
    const visible = canvasRef.current;
    if (page === null || viewport === null || visible === null || !containerWidth || !containerHeight) return;
    const buffer = document.createElement("canvas");
    const context = buffer.getContext("2d");
    const target = visible.getContext("2d");
    const extent = pdfBitmapSize(viewport, pixelRatio);
    const failDrawing = () => {
      visible.width = visible.height = 0;
      setFailed(true);
      setRenderState("failed");
    };
    if (!context || !target || !extent) return failDrawing();
    visible.style.width = viewport.width + "px";
    visible.style.height = viewport.height + "px";
    buffer.width = extent.width;
    buffer.height = extent.height;
    setFailed(false);
    setRenderState("rendering");
    let active = true;
    let renderTask;
    try {
      renderTask = page.render({
        canvasContext: context, viewport,
        transform: [buffer.width / viewport.width, 0, 0, buffer.height / viewport.height, 0, 0]
      });
    } catch {
      buffer.width = buffer.height = 0;
      return failDrawing();
    }
    void renderTask.promise.then(() => {
      if (!active) return;
      visible.width = buffer.width;
      visible.height = buffer.height;
      target.drawImage(buffer, 0, 0);
      setRenderState("rendered");
    }).catch(() => {
      if (active) failDrawing();
    }).finally(() => { buffer.width = buffer.height = 0; });
    return () => {
      active = false;
      renderTask.cancel();
    };
  }, [page, viewport, pixelRatio, !!containerWidth, !!containerHeight]);

  useLayoutEffect(() => {
    const visible = canvasRef.current;
    return () => { if (visible) visible.width = visible.height = 0; };
  }, [page]);

  const pageState = failed || renderState === "failed"
    ? "failed"
    : !nearViewport
      ? "deferred"
      : renderState;
  // A loaded PDF catalog is not a visible page. Keep the previous frame
  // until a page (or its error) can actually replace it.
  useLayoutEffect(() => {
    if (pageState === "rendered" || pageState === "failed") onPaint?.(pageState === "rendered" ? "ready" : "failed");
  }, [pageState, onPaint]);
  useEffect(() => {
    if (failed && nearViewport) return reportPageFailure();
  }, [failed, nearViewport, reportPageFailure]);
  const shouldRenderCanvas = nearViewport && page !== null;

  return (
    <div
      ref={pageRef}
      className="zc-preview-pdf-page"
      style={pageStyle}
      data-preview-pdf-page={pageNumber}
      data-preview-pdf-page-state={pageState}
    >
      {failed ? <span className="zc-preview-pdf-page-error" role="status">{pageErrorLabel}</span> : null}
      {shouldRenderCanvas ? <canvas ref={canvasRef} aria-label={"PDF page " + pageNumber} /> : null}
    </div>
  );
});

function PdfStatusMessage({ status, t }: { status: PdfStatus; t: ReturnType<typeof useI18nContext>["t"] }) {
  if (status === "loading") {
    return (
      <div className="zc-quick-preview-status" data-preview-pdf-message={status} role="status">
        <LoaderCircle className="animate-spin" size={22} aria-hidden="true" />
        <span>{t("previewLoading")}</span>
      </div>
    );
  }

  const title = status === "encrypted"
    ? t("previewPdfEncrypted")
    : status === "corrupt"
      ? t("previewPdfCorrupt")
      : status === "cancelled"
        ? t("previewCancelled")
        : status === "stale"
          ? t("previewCancelled")
          : status === "failed"
            ? t("previewPdfFailed")
            : t("previewLoading");
  const description = status === "encrypted" || status === "corrupt" || status === "failed"
    ? t("previewPdfFailedDescription")
    : t("previewLoading");
  return (
    <div className="zc-quick-preview-status is-terminal" data-preview-pdf-message={status}>
      <strong>{title}</strong>
      <span>{description}</span>
      {(status === "encrypted" || status === "corrupt" || status === "failed") && <OpenCurrentPreview />}
    </div>
  );
}

function clampScale(value: number) {
  if (!Number.isFinite(value) || value <= 0) return 1;
  return Math.min(3, Math.max(0.1, value));
}

export function pdfBitmapSize(page: PageSize, ratio: number) {
  const { width, height } = page;
  if (!(width > 0 && height > 0 && Number.isFinite(width * height))) return null;
  const density = Math.min(ratio, 8192 / width, 8192 / height, Math.sqrt(8_000_000 / (width * height)));
  return {width: Math.max(1, Math.floor(width * density)), height: Math.max(1, Math.floor(height * density))};
}
