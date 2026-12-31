/**
 * Give a detached Grid thumbnail's in-flight blob: image request a chance to
 * settle before revoking its URL. The ownership is deliberately independent
 * of React's mounted element; cleanup can run before the image load event.
 *
 * A watchdog bounds retained Blob memory if decoding never finishes. It is
 * not used to suppress image or console errors from the browser QA gate.
 */
export const THUMBNAIL_BLOB_SETTLE_TIMEOUT_MS = 10_000;

// Only detached images are eligible for eviction. Mounted thumbnails retain
// their own URL until the component hands it back.
export const MAX_SETTLING_THUMBNAILS = 96;
export const MAX_SETTLING_THUMBNAIL_BYTES = 32 * 1024 * 1024;
const mountedSizes = new Map<string, number>();
const settling = new Map<string, () => void>();
let settlingBytes = 0;

/** Track the encoded Blob size without keeping a second copy of the IPC bytes. */
export function createThumbnailBlobUrl(bytes: Uint8Array): string {
  // Blob copies the view. Avoid another full copy for ordinary IPC buffers.
  const view = bytes.buffer instanceof ArrayBuffer
    ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)
    : bytes.slice();
  const blob = new Blob([view], { type: "image/png" });
  const url = URL.createObjectURL(blob);
  mountedSizes.set(url, blob.size);
  return url;
}

export function releaseThumbnailBlobUrl(url: string, imageSettled: boolean): void {
  const size = mountedSizes.get(url) ?? 0;
  mountedSizes.delete(url);
  if (typeof URL === "undefined" || typeof URL.revokeObjectURL !== "function") return;
  const pending = settling.get(url);
  if (pending) {
    if (imageSettled) pending();
    return;
  }
  if (imageSettled || typeof Image === "undefined" || size > MAX_SETTLING_THUMBNAIL_BYTES) {
    URL.revokeObjectURL(url);
    return;
  }

  // Keep a detached image alive while its source is loading. An immediate
  // revoke here races the real Chromium <img> request after rapid unmounts.
  let probe: HTMLImageElement;
  try {
    probe = new Image();
  } catch {
    URL.revokeObjectURL(url);
    return;
  }
  let released = false;
  let timeout: ReturnType<typeof setTimeout> | undefined;
  const release = () => {
    if (released) return;
    released = true;
    settling.delete(url);
    settlingBytes -= size;
    probe.onload = null;
    probe.onerror = null;
    if (timeout !== undefined) clearTimeout(timeout);
    probe.removeAttribute?.("src");
    URL.revokeObjectURL(url);
  };
  // Prefer the newest detached fetches. Older ones have had longer to settle.
  while (settling.size >= MAX_SETTLING_THUMBNAILS || settlingBytes + size > MAX_SETTLING_THUMBNAIL_BYTES) {
    settling.values().next().value!();
  }
  settling.set(url, release);
  settlingBytes += size;
  probe.onload = release;
  probe.onerror = release;
  timeout = setTimeout(release, THUMBNAIL_BLOB_SETTLE_TIMEOUT_MS);
  try {
    probe.src = url;
  } catch {
    release();
  }
}
