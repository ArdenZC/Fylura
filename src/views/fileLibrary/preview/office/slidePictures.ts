import type { AssetSource } from "./parts";

type Listener = (url: string | null) => void;
type ImageEntry = {
  mime: string;
  listeners: Set<Listener>;
  url?: string | null;
  size: number;
  loading: boolean;
  retried?: boolean;
};

const MAX_RETAINED_BYTES = 32 * 1024 * 1024;
const MAX_ENTRIES = 64;

// Per-open document. Only mounted pictures queue reads. A single outstanding
// request also avoids racing the backend's non-blocking archive/decoder leases.
export class SlidePictures {
  private entries = new Map<string, ImageEntry>();
  private retained = 0;
  private busy = false;

  constructor(private source: AssetSource) {}

  watch(key: string, mime: string, listener: Listener) {
    let entry = this.entries.get(key);
    if (!entry) {
      this.trim(1, 0);
      if (this.entries.size >= MAX_ENTRIES) {
        listener(null);
        return;
      }
      entry = { mime, listeners: new Set(), size: 0, loading: false };
    }
    if (mime !== entry.mime) {
      listener(null);
      return;
    }
    this.entries.delete(key);
    this.entries.set(key, entry);
    entry.listeners.add(listener);
    if (entry.url !== undefined) listener(entry.url);
    else queueMicrotask(() => this.pump());
    return () => {
      entry.listeners.delete(listener);
      if (!entry.listeners.size && !entry.url && !entry.loading && this.entries.get(key) === entry)
        this.entries.delete(key);
    };
  }

  clear() {
    for (const entry of this.entries.values()) {
      entry.listeners.clear();
      if (entry.url) URL.revokeObjectURL(entry.url);
    }
    this.entries.clear();
    this.retained = 0;
  }

  private trim(count: number, bytes: number) {
    for (const [key, item] of this.entries) {
      if (this.entries.size + count <= MAX_ENTRIES && this.retained + bytes <= MAX_RETAINED_BYTES) break;
      if (item.listeners.size || item.loading) continue;
      if (item.url) URL.revokeObjectURL(item.url);
      this.retained -= item.size;
      this.entries.delete(key);
    }
  }

  private pump() {
    if (this.busy) return;
    for (const [key, entry] of this.entries) {
      if (!entry.listeners.size || entry.url !== undefined) continue;
      this.busy = entry.loading = true;
      const load = () => this.load(key, entry);
      void (this.source.schedulePicture?.(load) ?? load()).finally(() => {
        this.busy = entry.loading = false;
        this.pump();
      });
      break;
    }
  }

  private active(assetToken: string, entry: ImageEntry) {
    if (this.entries.get(assetToken) !== entry) return false;
    if (entry.listeners.size) return true;
    this.entries.delete(assetToken);
    return false;
  }

  private async load(assetToken: string, entry: ImageEntry) {
    if (!this.active(assetToken, entry)) return;
    const { request, previewId, requestId, sourceVersion } = this.source;
    const started = performance.now();
    let received = false;
    try {
      const asset = await request?.({ previewId, requestId, sourceVersion, assetToken });
      received = true;
      if (!this.active(assetToken, entry)) return;
      if (
        !asset ||
        asset.mediaType !== entry.mime ||
        !asset.bytes.length ||
        asset.bytes.length > 12 * 1024 * 1024
      )
        throw new Error("preview_office_media_invalid");
      this.trim(0, asset.bytes.length);
      if (this.retained + asset.bytes.length > MAX_RETAINED_BYTES)
        throw new Error("preview_office_media_limit");
      const blob = new Blob([Uint8Array.from(asset.bytes)], { type: entry.mime });
      entry.url = URL.createObjectURL(blob);
      entry.size = blob.size;
      this.retained += blob.size;
    } catch {
      if (!this.active(assetToken, entry)) return;
      // One slow read can hit the backend's eight-second deadline under
      // load. Put it behind other visible art, with the same session checks.
      // Never retry malformed results, fast denials, or departed slides.
      if (!received && !entry.retried && performance.now() - started >= 8000) {
        entry.retried = true;
        this.entries.delete(assetToken);
        this.entries.set(assetToken, entry);
        return;
      }
      entry.url = null;
    }
    for (const listener of entry.listeners) listener(entry.url);
  }
}
