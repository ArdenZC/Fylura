import { PDFDataRangeTransport } from "pdfjs-dist";
import type { PreviewAssetArtifact, PreviewAssetRequest } from "../../../../types/fileWorkspace";

export { GlobalWorkerOptions, getDocument } from "pdfjs-dist";
export type PreviewAssetRequestHandler = (request: PreviewAssetRequest) => Promise<PreviewAssetArtifact>;

export const PDF_RANGE_CHUNK_BYTES = 1024 * 1024;
const PDF_MEDIA_TYPE = "application/pdf";

/**
 * PDF.js asks for arbitrary [begin, end) ranges. This adapter splits every
 * request at the existing Preview Read Gate ceiling and keeps the browser
 * free of paths, URLs, and a full-document Uint8Array.
 */
export class PreviewPdfRangeTransport extends PDFDataRangeTransport {
  private aborted = false;
  private readonly requests = new Set<Promise<void>>();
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
    const operation = this.fetchRange(begin, end);
    this.requests.add(operation);
    void operation
      .catch((error: unknown) => {
        if (!this.aborted) this.errorHandler?.(error);
      })
      .finally(() => this.requests.delete(operation))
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
    const chunks: Uint8Array[] = [];
    let byteLength = 0;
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
      chunks.push(bytes);
      byteLength += bytes.byteLength;
      offset += bytes.byteLength;
      if (bytes.byteLength < maxBytes && offset < end) {
        throw new Error("preview_pdf_range_truncated");
      }
    }
    if (this.aborted) return;
    const merged = chunks.length === 1 ? chunks[0]! : new Uint8Array(byteLength);
    if (chunks.length > 1) {
      let cursor = 0;
      for (const chunk of chunks) {
        merged.set(chunk, cursor);
        cursor += chunk.byteLength;
      }
    }
    this.onDataRange(begin, merged);
    this.onDataProgress(end, this.length);
  }
}
