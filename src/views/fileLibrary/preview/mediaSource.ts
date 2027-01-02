import { convertFileSrc } from "@tauri-apps/api/core";
import type {
  PreviewAssetRequest,
  PreviewAssetArtifact,
  PreviewRepresentation
} from "../../../types/fileWorkspace";

export type Media = Extract<PreviewRepresentation, { family: "media" }>;
export type RequestAsset = (request: PreviewAssetRequest) => Promise<PreviewAssetArtifact>;
export const CHUNK = 1024 * 1024;
export const MAX_INLINE_MEDIA_BYTES = 16 * CHUNK;

// Never build a file:// URL or expose a source path to a decoder. A media URL
// is just the same session-bound request sent over the streaming transport.
export function previewStreamUrl(binding: PreviewAssetRequest, pcm = false) {
  const bytes = new TextEncoder().encode(JSON.stringify(binding));
  const key = btoa(String.fromCharCode(...bytes))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
  return convertFileSrc(pcm ? "pcm-" + key : key, "fylura-media");
}

export async function mediaBlob(
  media: Media,
  binding: PreviewAssetRequest,
  request: RequestAsset,
  signal: AbortSignal
) {
  if (media.lengthBytes > MAX_INLINE_MEDIA_BYTES) throw new Error("media_blob_limit");
  const parts: Uint8Array<ArrayBuffer>[] = [];
  for (let offsetBytes = 0; offsetBytes < media.lengthBytes; offsetBytes += CHUNK) {
    signal.throwIfAborted();
    const maxBytes = Math.min(CHUNK, media.lengthBytes - offsetBytes);
    const { mediaType, bytes } = await request({ ...binding, offsetBytes, maxBytes });
    signal.throwIfAborted();
    if (mediaType !== media.mediaType || bytes.length !== maxBytes) throw new Error("media_range_mismatch");
    parts.push(
      bytes.buffer instanceof ArrayBuffer
        ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)
        : Uint8Array.from(bytes)
    );
  }
  return new Blob(parts, { type: media.mediaType });
}

// One small, downsampled channel is enough to draw the overview. Playback
// never waits for the optional waveform or uses its decoded buffer.
export async function waveform(blob: Blob, seconds: number, signal: AbortSignal) {
  if (typeof OfflineAudioContext !== "function" || !Number.isFinite(seconds) || seconds <= 0 || seconds > 600)
    return "";
  const data = await blob.arrayBuffer();
  signal.throwIfAborted();
  const context = new OfflineAudioContext(1, 1, 8000);
  const decoded = await context.decodeAudioData(data);
  signal.throwIfAborted();
  const channel = decoded.getChannelData(0);
  return waveformOutline(channel);
}

export function waveformOutline(channel: Float32Array) {
  const count = 360;
  const peaks: number[] = [];
  let max = 0.02;
  for (let i = 0; i < count; i++) {
    const end = Math.floor(((i + 1) * channel.length) / count);
    let peak = 0;
    for (let j = Math.floor((i * channel.length) / count); j < end; j++)
      peak = Math.max(peak, Math.abs(channel[j]));
    peaks.push(peak);
    max = Math.max(peak, max);
  }
  // Constant tones and near-silence carry no useful shape. A flat filled
  // rectangle would compete visually with the actual seek track.
  const ranked = [...peaks].sort((a, b) => a - b);
  const floor = ranked[Math.floor(count * 0.05)];
  if (ranked[Math.floor(count * 0.95)] - floor < max * 0.06) return "";
  const outline = peaks.map((v, i) => {
    const smoothed = ((peaks[i - 1] ?? v) + v * 2 + (peaks[i + 1] ?? v)) / 4;
    return [i, Math.max(0.6, Math.round(((smoothed - floor) * 22) / (max - floor)))];
  });
  return outline
    .map(([x, y]) => x + "," + (24 - y))
    .concat(outline.reverse().map(([x, y]) => x + "," + (24 + y)))
    .join(" ");
}

// A request without a range on the current playback token can yield a
// bounded PCM rendition. It cannot return the original stream or a new URL.
export async function compatibleWave(
  binding: PreviewAssetRequest,
  request: RequestAsset,
  signal: AbortSignal
) {
  signal.throwIfAborted();
  const asset = await request(binding);
  signal.throwIfAborted();
  const b = asset.bytes;
  if (
    asset.mediaType !== "audio/wav" ||
    b.length <= 44 ||
    b.length > 16 * CHUNK ||
    b[0] !== 82 ||
    b[1] !== 73 ||
    b[2] !== 70 ||
    b[3] !== 70 ||
    b[8] !== 87 ||
    b[9] !== 65 ||
    b[10] !== 86 ||
    b[11] !== 69
  )
    throw new Error("preview_audio_decode_failed");
  return Uint8Array.from(b);
}
