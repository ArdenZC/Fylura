// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import type { PreviewAssetRequest, PreviewCapabilities } from "../src/types/fileWorkspace";
import { MediaPreview } from "../src/views/fileLibrary/preview/MediaPreview";
import { AudioTurnFrame, captureAudioFrame } from "../src/views/fileLibrary/preview/AudioStage";
import { CHUNK, type Media, type RequestAsset } from "../src/views/fileLibrary/preview/mediaSource";
import { PreviewFailureAction, PreviewOpenExternal } from "../src/views/fileLibrary/preview/PreviewOpenExternal";
import type { PreviewExperienceState } from "../src/views/fileLibrary/preview/previewExperienceController";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
const t = makeTranslator("en");
vi.mock("../src/contexts/AppContexts", () => ({ useI18nContext: () => ({ t }) }));
const openPreviewExternal = vi.hoisted(() => vi.fn(async (_: unknown) => {}));
vi.mock("../src/api/fileWorkspaceApi", () => ({ openPreviewExternal }));

const binding = { previewId: "session", requestId: "request", sourceVersion: "version", assetToken: "asset" };
const track: Media = { family: "media", assetToken: binding.assetToken, lengthBytes: CHUNK * 2, mediaType: "audio/flac" };
const movie: Media = { ...track, lengthBytes: CHUNK * 1024, mediaType: "video/mp4" };
const stream = vi.fn((key: string) => "https://fylura-media.localhost/" + (key.startsWith("pcm-") ? "pcm" : "original"));
let root: Root;
let host: HTMLDivElement;

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("__TAURI_INTERNALS__", { convertFileSrc: stream });
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

function show(media: Media, request: RequestAsset, awaitingSibling = false, onVideoSettled?: () => void) {
  const capabilities: PreviewCapabilities = {
    canSearch: false, canZoom: false, canPlayback: true, canSelectText: false, canNavigateInternal: false,
    canNavigateSiblings: true, canOpenExternal: true, canReveal: false, canRequestMaterialization: false
  };
  const source = { kind: "managed", fileId: "fixture" } as const;
  const state: PreviewExperienceState = {
    visible: true, host: "floating", frontendEpoch: 1, detailsOpen: false,
    source: { key: "key", generation: "gen", source: "library", previewSource: source, entryKind: "file", displayName: "demo" },
    previewId: binding.previewId, navigationBusy: false, awaitingSibling, phase: "content", navigation: null,
    snapshot: {
      ...binding, sessionId: "session", source, hostKind: "zen_floating", state: "ready",
      effectiveCapabilities: capabilities, representation: {
        representation: media, sourceVersion: binding.sourceVersion, capabilities, completeness: "complete", warnings: []
      }
    }
  };
  act(() => root.render(
    <PreviewFailureAction.Provider value={<PreviewOpenExternal state={state} />}>
      <MediaPreview {...binding} title="demo" media={media} request={request} t={t} onVideoSettled={onVideoSettled} />
    </PreviewFailureAction.Provider>
  ));
  return host.querySelector<HTMLMediaElement>("audio,video")!;
}

const send = (player: HTMLMediaElement, event: string) => act(() => {
  player.dispatchEvent(new Event(event));
});
const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

it.each([false, true])("retains only the audio labels and optional cover pixels on a turn (cover = %s)", artwork => {
  const audio = show(track, vi.fn()) as HTMLAudioElement;
  const stage = audio.parentElement!;
  stage.getBoundingClientRect = () => new DOMRect(0, 0, 620, 340);
  const drawImage = vi.fn();
  const context = vi.spyOn(HTMLCanvasElement.prototype, "getContext")
    .mockReturnValue({ drawImage } as unknown as CanvasRenderingContext2D);
  try {
    if (artwork) {
      const cover = document.createElement("img");
      stage.querySelector(".zc-media-art")!.replaceChildren(cover);
      cover.src = "blob:expired-cover";
      expect(captureAudioFrame(audio)).toBeUndefined();
      Object.defineProperties(cover, {
        complete: { value: true }, naturalWidth: { value: 3200 }, naturalHeight: { value: 2400 }
      });
    }
    const frame = captureAudioFrame(audio)!;
    expect(frame.height).toBe(340);
    if (artwork) expect(drawImage).toHaveBeenCalledWith(expect.any(HTMLImageElement), 0, 0, 600, 450);
    act(() => root.render(<AudioTurnFrame frame={frame} />));
    expect(host.querySelector(".zc-media-art " + (artwork ? "canvas" : "svg"))).not.toBeNull();
    expect(host.querySelector("strong")?.textContent).toBe("demo");
    expect(host.querySelector("span")?.textContent).toBe("FLAC");
    expect(host.querySelector("[src],audio,video,img,button,input")).toBeNull();
    expect(host.querySelector(".zc-preview-turn-frame")?.getAttribute("aria-hidden")).toBe("true");
    expect(host.innerHTML).not.toContain("blob:");
  } finally {
    context.mockRestore();
  }
});

it("reports a range-only playback failure once without downloading a large fallback", async () => {
  const request = vi.fn(async () => { throw new Error("unexpected blob read"); });
  const player = show(movie, request);
  Object.defineProperty(player, "error", { configurable: true, value: { code: 2 } });
  send(player, "error");
  send(player, "error");
  await advance(40000);
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(t("previewMediaLargeUnsupported"));
  expect(stream).toHaveBeenCalledTimes(1);
  expect(request).not.toHaveBeenCalled();
  expect(player.hasAttribute("src")).toBe(false);
});

it("detaches a revoked media stream and ignores delayed decoder errors and keepalives", async () => {
  const request = vi.fn(async (_: PreviewAssetRequest) => { throw new Error("Access revoked"); });
  const player = show(track, request);
  const pause = vi.spyOn(player, "pause");
  send(player, "loadedmetadata");
  await advance(20000);
  expect(request).toHaveBeenCalledWith({ ...binding, offsetBytes: 0, maxBytes: 1 });
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(t("previewMediaUnavailable"));
  expect(host.querySelector("[data-preview-open-external]")).toBeNull();
  expect(pause).toHaveBeenCalled();
  expect(player.hasAttribute("src")).toBe(false);
  send(player, "error");
  await advance(40000);
  expect(stream).toHaveBeenCalledOnce();
  expect(request).toHaveBeenCalledOnce();
});

it("discards a play rejection from the old transport after switching to a compatible stream", async () => {
  const player = show(track, vi.fn());
  let reject!: (error: Error) => void;
  vi.spyOn(player, "play").mockReturnValue(new Promise<void>((_, fail) => { reject = fail; }));
  act(() => host.querySelector<HTMLButtonElement>(".zc-media-play")!.click());
  send(player, "error");
  expect(player.src).toContain("/pcm");
  send(player, "loadedmetadata");
  await act(async () => reject(new Error("Previous transport interrupted")));
  expect(host.querySelector('[role="alert"]')).toBeNull();
  expect(host.querySelector(".zc-media-play")).not.toBeNull();
});

it("keeps a large failed clip range-only and blocks stale external opens during a pending move", async () => {
  const request = vi.fn();
  const settled = vi.fn();
  const player = show(movie, request, false, settled);
  await advance(15000);
  expect(settled).toHaveBeenCalledOnce();
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(t("previewMediaTimeout"));
  expect(request).not.toHaveBeenCalled();
  const button = () => host.querySelector<HTMLButtonElement>("[data-preview-open-external]")!;
  show(movie, request, true);
  expect(button().disabled).toBe(true);
  act(() => button().click());
  expect(openPreviewExternal).not.toHaveBeenCalled();
  show(movie, request);
  await act(async () => button().click());
  expect(openPreviewExternal).toHaveBeenCalledWith({
    previewId: binding.previewId, requestId: binding.requestId, sourceVersion: binding.sourceVersion
  });
  send(player, "error");
  await advance(40000);
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(t("previewMediaTimeout"));
  expect(request).not.toHaveBeenCalled();
});

it("keeps the previous frame through metadata and a recoverable failure until a frame is available", async () => {
  const settled = vi.fn();
  const request = vi.fn(async ({ maxBytes }: PreviewAssetRequest) => ({
    mediaType: movie.mediaType, bytes: new Uint8Array(maxBytes!)
  }));
  const clip = { ...movie, lengthBytes: CHUNK + 3 };
  const player = show(clip, request, false, settled);
  Object.defineProperty(player, "readyState", { configurable: true, value: 1 });
  send(player, "loadedmetadata");
  send(player, "loadeddata");
  expect(settled).not.toHaveBeenCalled();
  await act(async () => { player.dispatchEvent(new Event("error")); });
  expect(request).toHaveBeenCalledTimes(2);
  expect(settled).not.toHaveBeenCalled();
  Object.defineProperty(player, "readyState", { configurable: true, value: 2 });
  send(player, "loadeddata");
  expect(settled).toHaveBeenCalledOnce();
});

it("does not replay a departed video or finish a stale fallback when a pending range resolves", async () => {
  let finish!: () => void;
  const pending = new Promise<void>(resolve => { finish = resolve; });
  const request = vi.fn(async ({ maxBytes }: PreviewAssetRequest) => {
    await pending;
    return { mediaType: movie.mediaType, bytes: new Uint8Array(maxBytes!) };
  });
  const settled = vi.fn();
  const create = vi.spyOn(URL, "createObjectURL");
  const player = show({ ...movie, lengthBytes: 3 * CHUNK }, request, false, settled);
  send(player, "error");
  send(player, "error");
  expect(host.querySelector('[role="alert"]')).toBeNull();
  act(() => root.render(null));
  await act(async () => finish());
  await advance(40000);
  expect(player.hasAttribute("src")).toBe(false);
  expect(request).toHaveBeenCalledExactlyOnceWith({ ...binding, offsetBytes: 0, maxBytes: CHUNK });
  expect(create).not.toHaveBeenCalled();
  expect(settled).not.toHaveBeenCalled();
});
