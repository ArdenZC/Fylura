// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import { MediaControls } from "../src/views/fileLibrary/preview/MediaControls";
import { CHUNK, mediaBlob, waveformOutline } from "../src/views/fileLibrary/preview/mediaSource";
import type { PreviewAssetRequest } from "../src/types/fileWorkspace";

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const binding = { previewId: "session", requestId: "request", sourceVersion: "version", assetToken: "asset" };
const media = { family: "media" as const, assetToken: binding.assetToken, lengthBytes: CHUNK + 5, mediaType: "audio/wav" };

it("reads only the permitted bytes and stops pulling media when switching files", async () => {
  const signal = new AbortController();
  const read = vi.fn(async (request: PreviewAssetRequest) => ({
    mediaType: media.mediaType, bytes: new Uint8Array(request.maxBytes!)
  }));
  const blob = await mediaBlob(media, binding, read, signal.signal);
  expect(blob.size).toBe(CHUNK + 5);
  expect(read.mock.calls.map(([part]) => part)).toEqual([
    { ...binding, offsetBytes: 0, maxBytes: CHUNK },
    { ...binding, offsetBytes: CHUNK, maxBytes: 5 }
  ]);
  const interrupted = vi.fn(async (request: PreviewAssetRequest) => {
    signal.abort();
    return read(request);
  });
  await expect(mediaBlob(media, binding, interrupted, signal.signal)).rejects.toThrow();
  expect(interrupted).toHaveBeenCalledTimes(1);
});

it("rejects unexpected media responses and never buffers oversized clips", async () => {
  const signal = new AbortController().signal;
  const wrongType = vi.fn(async () => ({ mediaType: "image/png", bytes: new Uint8Array(CHUNK) }));
  await expect(mediaBlob({ ...media, lengthBytes: 17 * CHUNK }, binding, wrongType, signal))
    .rejects.toThrow("media_blob_limit");
  expect(wrongType).not.toHaveBeenCalled();
  await expect(mediaBlob(media, binding, wrongType, signal)).rejects.toThrow("media_range_mismatch");
  await expect(mediaBlob(media, binding, async () => ({
    mediaType: media.mediaType, bytes: new Uint8Array(1)
  }), signal)).rejects.toThrow("media_range_mismatch");
});

it("omits the waveform for silence and constant levels instead of painting a solid rectangle", () => {
  expect(waveformOutline(new Float32Array(3600))).toBe("");
  expect(waveformOutline(new Float32Array(3600).fill(0.8))).toBe("");
  const varying = Float32Array.from({length: 3600}, (_, index) => Math.sin(index / 300));
  const shape = waveformOutline(varying);
  expect(shape.split(" ")).toHaveLength(720);
  expect(shape).not.toMatch(/NaN|Infinity/);
});

it("keeps the media controls accessible, with independent seek, mute, rotate and speed controls", () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const player = { current: document.createElement("video") };
  const seek = vi.fn(), toggle = vi.fn(), rotate = vi.fn(), toggleFull = vi.fn();
  const t = makeTranslator("en");
  const click = (label: string) => act(() => host.querySelector<HTMLButtonElement>('button[aria-label="' + label + '"]')!.click());
  try {
    act(() => root.render(<MediaControls {...{player, seek, toggle, rotate, toggleFull, t}}
      position={15} duration={60} video full={false} playing={false} wave="" />));
    expect(host.querySelectorAll('input[type="range"]')).toHaveLength(2);
    expect(host.querySelector('[aria-label="Seek"]')?.getAttribute("aria-valuetext")).toBe("0:15");
    expect(host.querySelector<HTMLElement>(".zc-media-level")?.style.width).toBe("25%");
    click("Play");
    click("Back 10 seconds");
    click("Forward 10 seconds");
    expect(toggle).toHaveBeenCalledOnce();
    expect(seek.mock.calls).toEqual([[5], [25]]);
    click("Mute");
    expect(player.current.muted).toBe(true);
    click("Unmute");
    expect(player.current.muted).toBe(false);
    const speed = host.querySelector("select")!;
    act(() => {
      speed.value = "1.5";
      speed.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(player.current.playbackRate).toBe(1.5);
    click("Rotate clockwise");
    click("Enter full screen");
    expect(rotate).toHaveBeenCalledOnce();
    expect(toggleFull).toHaveBeenCalledOnce();
  } finally {
    act(() => root.unmount());
    host.remove();
  }
});
