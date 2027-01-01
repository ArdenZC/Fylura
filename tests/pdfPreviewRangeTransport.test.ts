import { describe, expect, it, vi } from "vitest";
import { pdfPageNumbers, watchPdfResolution } from "../src/views/fileLibrary/preview/renderers/PdfPreviewRenderer";
import {
  PreviewPdfRangeTransport,
  PDF_RANGE_CHUNK_BYTES,
  PDF_MAX_RANGE_BYTES,
  PDF_MAX_IN_FLIGHT_BYTES
} from "../src/views/fileLibrary/preview/renderers/pdfRangeTransport";
import type { PreviewAssetRequest } from "../src/types/fileWorkspace";

const request: Omit<PreviewAssetRequest, "offsetBytes" | "maxBytes"> = {
  previewId: "preview-pdf",
  requestId: "request-pdf",
  sourceVersion: "source-pdf",
  assetToken: "asset-pdf"
};

it("observes display density changes without a resize and releases the active query", () => {
  const queries: EventTarget[] = [];
  const display = {
    devicePixelRatio: 1,
    matchMedia: vi.fn((_query: string) => {
      const media = new EventTarget();
      queries.push(media);
      return media;
    })
  };
  vi.stubGlobal("window", display);
  try {
    const notify = vi.fn();
    const stop = watchPdfResolution(notify);
    display.devicePixelRatio = 2;
    queries[0].dispatchEvent(new Event("change"));
    expect(display.matchMedia).toHaveBeenLastCalledWith("(resolution: 2dppx)");
    queries[0].dispatchEvent(new Event("change"));
    display.devicePixelRatio = 1.25;
    queries[1].dispatchEvent(new Event("change"));
    expect(display.matchMedia).toHaveBeenLastCalledWith("(resolution: 1.25dppx)");
    stop();
    queries[2].dispatchEvent(new Event("change"));
    expect(notify).toHaveBeenCalledTimes(2);
  } finally {
    vi.unstubAllGlobals();
  }
});

describe("PreviewPdfRangeTransport", () => {
  it.each([
    [1, 1],
    [12, 12],
    [200, 200]
  ])("keeps the full logical page list for %i pages", (totalPages, expectedLength) => {
    const pages = pdfPageNumbers(totalPages);
    expect(pages).toHaveLength(expectedLength);
    expect(pages[0]).toBe(1);
    expect(pages.at(-1)).toBe(expectedLength);
  });

  it("keeps each backend read at one MiB while returning one contiguous PDF.js range", async () => {
    const calls: PreviewAssetRequest[] = [];
    const ranges: Array<{ begin: number; length: number }> = [];
    const transport = new PreviewPdfRangeTransport(
      3 * PDF_RANGE_CHUNK_BYTES,
      request,
      async (nextRequest) => {
        calls.push(nextRequest);
        return {
          mediaType: "application/pdf",
          bytes: new Uint8Array(nextRequest.maxBytes ?? 0)
        };
      }
    );
    transport.onDataRange = (begin, bytes) => {
      ranges.push({ begin, length: bytes?.byteLength ?? 0 });
    };

    transport.requestDataRange(0, 2 * PDF_RANGE_CHUNK_BYTES + 128);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(calls.map(({ offsetBytes, maxBytes }) => [offsetBytes, maxBytes])).toEqual([
      [0, PDF_RANGE_CHUNK_BYTES],
      [PDF_RANGE_CHUNK_BYTES, PDF_RANGE_CHUNK_BYTES],
      [2 * PDF_RANGE_CHUNK_BYTES, 128]
    ]);
    expect(calls.every(({ maxBytes }) => maxBytes !== undefined && maxBytes <= PDF_RANGE_CHUNK_BYTES)).toBe(true);
    expect(ranges).toEqual([{ begin: 0, length: 2 * PDF_RANGE_CHUNK_BYTES + 128 }]);
  });

  it("bounds a single aggregate before admitting any IPC", () => {
    const read = vi.fn();
    const transport = new PreviewPdfRangeTransport(512 * PDF_RANGE_CHUNK_BYTES, request, read);
    const error = vi.fn();
    transport.setErrorHandler(error);
    transport.requestDataRange(0, PDF_MAX_RANGE_BYTES + 1);
    expect(read).not.toHaveBeenCalled();
    expect(error).toHaveBeenCalledWith(new Error("preview_pdf_range_budget_exceeded"));
  });

  it("accounts for pending IPC across documents until even aborted reads settle", async () => {
    let release!: () => void;
    const pending = new Promise<void>((resolve) => { release = resolve; });
    const read = vi.fn(async () => {
      await pending;
      return { mediaType: "application/pdf", bytes: new Uint8Array(PDF_RANGE_CHUNK_BYTES) };
    });
    const transport = new PreviewPdfRangeTransport(PDF_MAX_RANGE_BYTES, request, read);
    const other = new PreviewPdfRangeTransport(PDF_MAX_RANGE_BYTES, request, read);
    const error = vi.fn();
    other.setErrorHandler(error);
    const accepted = Math.floor(PDF_MAX_IN_FLIGHT_BYTES / (PDF_MAX_RANGE_BYTES + PDF_RANGE_CHUNK_BYTES));
    for (let i = 0; i < accepted; i++) transport.requestDataRange(0, PDF_MAX_RANGE_BYTES);
    transport.abort();
    other.requestDataRange(0, PDF_MAX_RANGE_BYTES);
    expect(error).toHaveBeenCalledTimes(1);
    expect(read).toHaveBeenCalledTimes(accepted);
    release();
    await new Promise((resolve) => setTimeout(resolve, 0));
    other.requestDataRange(0, PDF_MAX_RANGE_BYTES);
    expect(read).toHaveBeenCalledTimes(accepted + 1);
    other.abort();
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

  it("stops reading and publishing when closed during the first chunk", async () => {
    const calls: PreviewAssetRequest[] = [];
    const transport = new PreviewPdfRangeTransport(2 * PDF_RANGE_CHUNK_BYTES, request, async (read) => {
      calls.push(read);
      return { mediaType: "application/pdf", bytes: new Uint8Array(PDF_RANGE_CHUNK_BYTES) };
    });
    let published = false;
    transport.onDataRange = () => { published = true; };
    transport.requestDataRange(0, 2 * PDF_RANGE_CHUNK_BYTES);
    transport.abort();
    transport.requestDataRange(0, PDF_RANGE_CHUNK_BYTES);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(calls).toHaveLength(1);
    expect(published).toBe(false);
  });

  it("reports a bounded read failure and does not leave PDF.js waiting forever", async () => {
    const errors: unknown[] = [];
    const transport = new PreviewPdfRangeTransport(
      PDF_RANGE_CHUNK_BYTES,
      request,
      async () => {
        throw new Error("read-denied");
      }
    );
    transport.setErrorHandler((error) => errors.push(error));
    transport.requestDataRange(0, 128);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(errors).toHaveLength(1);
    expect((errors[0] as Error).message).toBe("read-denied");
  });
});
