import { PDFDataRangeTransport } from "pdfjs-dist";
import type { PreviewAssetArtifact, PreviewAssetRequest } from "../../../../types/fileWorkspace";

export { GlobalWorkerOptions, getDocument } from "pdfjs-dist";
export type PreviewAssetRequestHandler = (request: PreviewAssetRequest) => Promise<PreviewAssetArtifact>;

export const PDF_RANGE_CHUNK_BYTES = 1024 * 1024;
const PDF_MEDIA_TYPE = "application/pdf";

// A PDF.js range must arrive as one contiguous buffer. Reserve its output
// and one transient IPC chunk before allocating either. All open transports
// in this renderer share the same budget until their reads actually settle.
export const PDF_MAX_RANGE_BYTES = 8 * PDF_RANGE_CHUNK_BYTES;
export const PDF_MAX_IN_FLIGHT_BYTES = 32 * PDF_RANGE_CHUNK_BYTES;
const PDF_MAX_IN_FLIGHT_REQUESTS = 32;
let reservedBytes = 0;
let activeRequests = 0;

/**
 * PDF.js asks for arbitrary [begin, end) ranges. This adapter splits every
 * request at the existing Preview Read Gate ceiling and keeps the browser
 * free of paths, URLs, and a full-document Uint8Array.
 */
export class PreviewPdfRangeTransport extends PDFDataRangeTransport {
  private aborted = false;
  private errorHandler: ((error: unknown) => void) | null = null;

  constructor(
    length: number,
    private readonly request: Omit<PreviewAssetRequest, "offsetBytes" | "maxBytes">,
    private readonly requestPreviewAsset: PreviewAssetRequestHandler,
    contentDispositionFilename?: string
  ) {
    super(length, null, false, contentDispositionFilename);
  }

  override requestDataRange(begin: number, end: number) {
    if (
      this.aborted
      || !Number.isSafeInteger(begin)
      || !Number.isSafeInteger(end)
      || begin < 0
      || end <= begin
      || end > this.length
    ) return;
    const length = end - begin;
    const reservation = length + Math.min(PDF_RANGE_CHUNK_BYTES, length);
    if (length > PDF_MAX_RANGE_BYTES
      || activeRequests >= PDF_MAX_IN_FLIGHT_REQUESTS
      || reservation > PDF_MAX_IN_FLIGHT_BYTES - reservedBytes) {
      this.errorHandler?.(new Error("preview_pdf_range_budget_exceeded"));
      return;
    }
    reservedBytes += reservation;
    activeRequests++;
    void this.fetchRange(begin, end)
      .catch((error: unknown) => {
        if (!this.aborted) this.errorHandler?.(error);
      })
      .finally(() => {
        reservedBytes -= reservation;
        activeRequests--;
      })
      .catch(() => undefined);
  }

  override abort() {
    this.aborted = true;
  }

  setErrorHandler(handler: (error: unknown) => void) {
    this.errorHandler = handler;
  }

  private async fetchRange(begin: number, end: number) {
    let offset = begin;
    const merged = new Uint8Array(end - begin);
    while (!this.aborted && offset < end) {
      const maxBytes = Math.min(PDF_RANGE_CHUNK_BYTES, end - offset);
      const artifact = await this.requestPreviewAsset({
        ...this.request,
        offsetBytes: offset,
        maxBytes
      });
      if (this.aborted) return;
      if (artifact.mediaType.toLowerCase() !== PDF_MEDIA_TYPE) {
        throw new Error("preview_pdf_media_type_invalid");
      }
      const bytes = artifact.bytes instanceof Uint8Array
        ? artifact.bytes
        : new Uint8Array(artifact.bytes);
      if (bytes.byteLength !== maxBytes) {
        throw new Error("preview_pdf_range_invalid");
      }
      merged.set(bytes, offset - begin);
      offset += bytes.byteLength;
    }
    if (this.aborted) return;
    this.onDataRange(begin, merged);
    this.onDataProgress(end, this.length);
  }
}
