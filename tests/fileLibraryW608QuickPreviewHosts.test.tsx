// @vitest-environment happy-dom

import { act, createElement, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import type {
  PreviewAssetArtifact,
  PreviewCapabilities,
  PreviewHostKind,
  PreviewSnapshot
} from "../src/types/fileWorkspace";
import type { Translator } from "../src/types/ui";
import type { PreviewExperienceState } from "../src/views/fileLibrary/preview/previewExperienceController";
import type { PreviewSourceProjection } from "../src/views/fileLibrary/preview/previewSource";

const hostHarness = vi.hoisted(() => ({
  value: null as {
    controller: Record<string, unknown>;
    state: PreviewExperienceState;
  } | null,
  t: ((key: string) => key) as Translator
}));

vi.mock("../src/contexts/AppContexts", () => ({
  useI18nContext: () => ({ language: "en", t: hostHarness.t })
}));

vi.mock("../src/views/fileLibrary/preview/PreviewExperienceProvider", () => ({
  usePreviewExperience: () => hostHarness.value
}));

vi.mock("../src/components/modal/ModalPortal", () => ({
  ModalPortal: ({ children }: { children: ReactNode }) => children
}));

const openPreviewExternal = vi.hoisted(() => vi.fn(async (_: unknown) => {}));
vi.mock("../src/api/fileWorkspaceApi", () => ({ openPreviewExternal }));

import { ZenFloatingQuickPreview } from "../src/views/fileLibrary/preview/ZenFloatingQuickPreview";
import { ZenPinnedPreview } from "../src/views/fileLibrary/preview/ZenPinnedPreview";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const capabilities: PreviewCapabilities = {
  canSearch: false,
  canZoom: false,
  canPlayback: false,
  canSelectText: false,
  canNavigateInternal: false,
  canNavigateSiblings: false,
  canOpenExternal: false,
  canReveal: false,
  canRequestMaterialization: false
};

const source: PreviewSourceProjection = {
  key: "library:query:1:preview-w608-host",
  generation: "library:query:1",
  source: "library",
  previewSource: { kind: "managed", fileId: "preview-w608-host" },
  displayName: "preview-w608-host.png",
  entryKind: "file",
  extension: "png"
};

function imageSnapshot(hostKind: PreviewHostKind): PreviewSnapshot {
  return {
    previewId: `preview-w608-${hostKind}`,
    sessionId: `session-w608-${hostKind}`,
    requestId: `request-w608-${hostKind}`,
    source: source.previewSource,
    hostKind,
    state: "ready",
    sourceVersion: `version-w608-${hostKind}`,
    representation: {
      sourceVersion: `version-w608-${hostKind}`,
      representation: { family: "image", assetToken: `image-w608-${hostKind}`, mediaType: "image/png" },
      completeness: "complete",
      warnings: [],
      capabilities
    },
    effectiveCapabilities: capabilities
  };
}

function previewState(host: "floating" | "pinned"): PreviewExperienceState {
  const hostKind: PreviewHostKind = host === "floating" ? "zen_floating" : "zen_pinned";
  return {
    visible: true,
    host,
    detailsOpen: false,
    frontendEpoch: 1,
    source,
    previewId: `preview-w608-${hostKind}`,
    snapshot: imageSnapshot(hostKind),
    phase: "content",
    navigation: null,
    navigationBusy: false
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((resolvePromise) => {
    resolve = resolvePromise;
  });
  return { promise, resolve };
}

async function settle() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

describe("W6-08 Quick Preview image host projection", () => {
  it("leaves Escape to the active editor, context menu, dialog or IME before dismissing a pinned preview", () => {
    const container = document.body.appendChild(document.createElement("div"));
    const root = createRoot(container);
    const close = vi.fn(() => true);
    const restoreFocusTarget = vi.fn(() => null);
    hostHarness.value = {
      controller: { close, restoreFocusTarget },
      state: { ...previewState("pinned"), snapshot: null, phase: "resolving" }
    };
    const escape = (target: HTMLElement, init?: KeyboardEventInit, keyCode?: number) => {
      const event = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true, ...init });
      if (keyCode) Object.defineProperty(event, "keyCode", { value: keyCode });
      act(() => { target.dispatchEvent(event); });
      return event.defaultPrevented;
    };
    try {
      act(() => root.render(createElement(ZenPinnedPreview)));
      const card = container.querySelector<HTMLElement>("[data-preview-card]")!;
      const editor = document.body.appendChild(document.createElement("input"));
      const menu = document.body.appendChild(document.createElement("div"));
      menu.setAttribute("role", "menu");
      // The file context menu consumes Escape without stopping propagation.
      menu.onkeydown = event => { event.preventDefault(); };
      expect(escape(menu)).toBe(true);
      expect(escape(editor)).toBe(false);
      expect(escape(card, { isComposing: true })).toBe(false);
      expect(escape(card, {}, 229)).toBe(false);
      expect(escape(document.body, { repeat: true })).toBe(false);
      const modal = document.body.appendChild(document.createElement("section"));
      modal.setAttribute("aria-modal", "true");
      expect(escape(modal)).toBe(false);
      modal.remove();
      expect(close).not.toHaveBeenCalled();
      expect(restoreFocusTarget).not.toHaveBeenCalled();
      const scrubber = card.appendChild(document.createElement("input"));
      scrubber.type = "range";
      expect(escape(scrubber)).toBe(true);
      expect(close).toHaveBeenCalledExactlyOnceWith("escape");
    } finally {
      act(() => root.unmount());
      container.remove();
      hostHarness.value = null;
    }
  });

  it("lets a wide reading area pan before navigating to another file", () => {
    const container = document.body.appendChild(document.createElement("div"));
    const root = createRoot(container);
    const moveSibling = vi.fn(async () => true);
    hostHarness.value = {
      controller: { close: vi.fn(), moveSibling },
      state: { ...previewState("floating"), phase: "resolving", snapshot: null,
        navigation: { source: source.source, generation: source.generation, currentKey: source.key,
          currentIndex: 1, loadedCount: 3, previousAvailable: true, nextAvailable: true, hasMore: false } }
    };
    try {
      act(() => root.render(createElement(ZenFloatingQuickPreview)));
      const card = container.querySelector<HTMLElement>("[data-preview-card]")!;
      const press = (target: HTMLElement) => {
        const event = new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true });
        act(() => { target.dispatchEvent(event); });
        return event.defaultPrevented;
      };
      for (const className of ["zc-office-page", "zc-preview-table-scroll", "zc-page-paper", "zc-preview-pdf-scroll"]) {
        const scroller = card.appendChild(document.createElement("div"));
        scroller.className = className;
        Object.defineProperties(scroller, { scrollWidth: { value: 1200 }, clientWidth: { value: 480 } });
        const child = scroller.appendChild(document.createElement("div"));
        child.className = "zc-preview-reader-body";
        expect(press(scroller)).toBe(false);
        expect(press(child)).toBe(false);
      }
      expect(moveSibling).not.toHaveBeenCalled();
      expect(press(card)).toBe(true);
      expect(moveSibling).toHaveBeenCalledExactlyOnceWith("next");
    } finally {
      act(() => root.unmount());
      container.remove();
      hostHarness.value = null;
    }
  });

  it("stops streaming audio on input and holds only its labels until the next video has pixels", () => {
    const container = document.body.appendChild(document.createElement("div"));
    const root = createRoot(container);
    const requestPreviewAsset = vi.fn();
    const moveSibling = vi.fn(async () => true);
    const api = { convertFileSrc: vi.fn(() => "https://fylura-media.localhost/opaque") };
    vi.stubGlobal("__TAURI_INTERNALS__", api);
    const caps = { ...capabilities, canPlayback: true };
    const snapshot = imageSnapshot("zen_floating");
    const state: PreviewExperienceState = {
      ...previewState("floating"),
      source: { ...source, displayName: "track.flac", extension: "flac" },
      navigation: { source: source.source, generation: source.generation, currentKey: source.key,
        currentIndex: 0, loadedCount: 2, previousAvailable: false, nextAvailable: true, hasMore: false },
      snapshot: { ...snapshot, effectiveCapabilities: caps, representation: {
        ...snapshot.representation!, capabilities: caps, representation: {
          family: "media", mediaType: "audio/flac", lengthBytes: 2 * 1024 * 1024, assetToken: "track"
        }
      }}
    };
    const controller = { requestPreviewAsset, moveSibling };
    try {
      hostHarness.value = { controller, state };
      act(() => root.render(createElement(ZenFloatingQuickPreview)));
      const player = container.querySelector("audio")!;
      expect(api.convertFileSrc).toHaveBeenCalledWith(expect.any(String), "fylura-media");
      expect(requestPreviewAsset).not.toHaveBeenCalled();
      const pause = vi.spyOn(player, "pause");
      const card = container.querySelector("[data-preview-card]")!;
      const held = () => card.querySelector(".zc-preview-turn-frame:not([hidden])");
      player.parentElement!.getBoundingClientRect = () => new DOMRect(0, 0, 620, 340);
      card.querySelector(".zc-quick-preview-content")!.getBoundingClientRect = () => new DOMRect(0, 0, 620, 450);
      const press = (key: string) => act(() => {
        card.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
      });
      press("ArrowLeft");
      expect(pause).not.toHaveBeenCalled();
      press("ArrowRight");
      expect(pause).toHaveBeenCalledOnce();
      expect(moveSibling).toHaveBeenCalledWith("next");
      const next = { ...state, frontendEpoch: 2, source: { ...source, key: "next", extension: "mp4", displayName: "next.mp4" } };
      hostHarness.value = { controller, state: { ...next, phase: "resolving", snapshot: null } };
      act(() => root.render(createElement(ZenFloatingQuickPreview)));
      expect(player.hasAttribute("src")).toBe(false);
      expect(container.querySelector("audio")).toBeNull();
      expect(held()?.textContent).toContain("track.flac");
      expect(held()?.querySelector("[src],button,input")).toBeNull();
      hostHarness.value = { controller, state: { ...next, snapshot: {
        ...snapshot, effectiveCapabilities: caps, requestId: "movie", representation: {
          ...snapshot.representation!, capabilities: caps, representation: {
            family: "media", mediaType: "video/mp4", lengthBytes: 2 * 1024 * 1024, assetToken: "clip"
          }
        }
      } } };
      act(() => root.render(createElement(ZenFloatingQuickPreview)));
      const video = card.querySelector("video")!;
      act(() => { video.dispatchEvent(new Event("loadedmetadata")); });
      expect(held()?.textContent).toContain("track.flac");
      Object.defineProperty(video, "readyState", { value: 2 });
      act(() => { video.dispatchEvent(new Event("loadeddata")); });
      expect(held()).toBeNull();
      expect(card.querySelector(".zc-quick-preview-content")?.hasAttribute("inert")).toBe(false);
      expect(card.textContent).not.toContain("track.flac");
      expect(requestPreviewAsset).not.toHaveBeenCalled();
    } finally {
      act(() => root.unmount());
      vi.unstubAllGlobals();
      container.remove();
      hostHarness.value = null;
    }
  });

  it("offers only a current, authorized system action and keeps launch errors local", async () => {
    const container = document.body.appendChild(document.createElement("div"));
    const root = createRoot(container);
    hostHarness.t = makeTranslator("en");
    const caps = { ...capabilities, canOpenExternal: true };
    const snapshot = imageSnapshot("zen_floating");
    const state: PreviewExperienceState = {
      ...previewState("floating"), phase: "metadata_fallback",
      snapshot: { ...snapshot, effectiveCapabilities: caps, representation: {
        ...snapshot.representation!, capabilities: caps, representation: {
          family: "metadata", metadata: {
            displayName: source.displayName, mediaType: null, extension: "png", sizeBytes: 32,
            modifiedAtEpochMs: null, materialization: "boundary_readable", readEligibility: "eligible"
          }
        }
      }}
    };
    const render = (next: PreviewExperienceState) => {
      hostHarness.value = { controller: {}, state: next };
      act(() => root.render(createElement(ZenFloatingQuickPreview)));
    };
    const current = () => container.querySelector<HTMLButtonElement>("[data-preview-open-external]");
    try {
      render(state);
      expect(current()?.textContent).toContain("Open in default app");
      expect(openPreviewExternal).not.toHaveBeenCalled();
      render({ ...state, navigationBusy: true });
      expect(current()?.disabled).toBe(true);
      render(state);
      openPreviewExternal.mockRejectedValueOnce(new Error("private OS error"));
      await act(async () => current()!.click());
      expect(openPreviewExternal).toHaveBeenCalledWith({
        previewId: snapshot.previewId, requestId: snapshot.requestId, sourceVersion: snapshot.sourceVersion
      });
      expect(container.querySelector('[role="alert"]')?.textContent).toContain("a default app");
      expect(container.textContent).not.toContain("private OS error");
      for (const overrides of [
        { effectiveCapabilities: capabilities }, { sourceVersion: "changed" }, { state: "cancelled" as const },
        { previewId: "other" }, { representation: { ...state.snapshot!.representation!, capabilities } }
      ]) {
        render({ ...state, snapshot: { ...state.snapshot!, ...overrides } });
        expect(current()).toBeNull();
      }
      render({ ...state, frontendEpoch: 2, source: { ...source, entryKind: "directory" } });
      expect(current()).toBeNull();
    } finally {
      act(() => root.unmount());
      container.remove();
      hostHarness.value = null;
    }
  });

  it("sizes floating previews before loading and never resizes pinned panels", () => {
    const container = document.body.appendChild(document.createElement("div"));
    const root = createRoot(container);
    hostHarness.t = makeTranslator("en");
    const state = { ...previewState("floating"), phase: "resolving" as const, snapshot: null };
    try {
      for (const [name, layout] of Object.entries({
        "a.mp3": "audio", "a.MOV": "video", "a.Doc": "pages", "a.docx": "pages", "a.xls": "sheet",
        "a.ods": "sheet", "a.ppt": "slides", "a.html": "text", "a.7z": "archive", "a.heic": "image",
        "a.unknown": "file", "folder.wav": "folder"
      })) {
        hostHarness.value = { controller: {}, state: { ...state,
          source: { ...source, displayName: name, entryKind: layout === "folder" ? "directory" : "file", extension: undefined }
        }};
        act(() => root.render(createElement(ZenFloatingQuickPreview)));
        expect(container.querySelector<HTMLElement>("[data-preview-card]")?.dataset.previewSize).toBe(layout);
      }
      hostHarness.value = { controller: {}, state: { ...state, host: "pinned" } };
      act(() => root.render(createElement(ZenPinnedPreview)));
      expect(container.querySelector("[data-preview-card]")).not.toBeNull();
      expect(container.querySelector("[data-preview-size]")).toBeNull();
    } finally {
      act(() => root.unmount());
      container.remove();
      hostHarness.value = null;
    }
  });

  it("keeps short text separate from collapsed find and skips transient progress on a fast turn", () => {
    vi.useFakeTimers();
    const container = document.body.appendChild(document.createElement("div"));
    const root = createRoot(container);
    const caps = { ...capabilities, canSearch: true, canZoom: true, canSelectText: true };
    const snapshot = imageSnapshot("zen_floating");
    const state: PreviewExperienceState = {
      ...previewState("floating"),
      source: { ...source, extension: "ini", displayName: "config.ini" },
      snapshot: { ...snapshot, effectiveCapabilities: caps, representation: {
        ...snapshot.representation!, capabilities: caps, representation: { family: "text", text: "[General]", language: null }
      } }
    };
    const close = vi.fn();
    const show = (next: PreviewExperienceState) => {
      hostHarness.value = { controller: { close }, state: next };
      act(() => root.render(createElement(ZenFloatingQuickPreview)));
    };
    try {
      hostHarness.t = makeTranslator("en");
      show(state);
      const card = container.querySelector<HTMLElement>("[data-preview-card]")!;
      const tools = () => card.querySelector<HTMLElement>(".zc-preview-reader-tools")!;
      const button = card.querySelector<HTMLButtonElement>("header [data-reader-find]")!;
      expect(card.querySelector(".zc-preview-representation-meta")).toBeNull();
      expect(card.querySelector("pre")?.textContent).toBe("[General]");
      expect(tools().hidden).toBe(true);
      const ime = (target: HTMLElement, key: string, legacy: boolean) => {
        const event = new KeyboardEvent("keydown", {
          key, ctrlKey: key === "f", isComposing: !legacy, bubbles: true, cancelable: true
        });
        if (legacy) Object.defineProperty(event, "keyCode", { value: 229 });
        act(() => { target.dispatchEvent(event); });
        expect(event.defaultPrevented).toBe(false);
      };
      for (const legacy of [true, false]) ime(card, "f", legacy);
      expect(tools().hidden).toBe(true);
      for (const keys of [{ ctrlKey: true }, { metaKey: true }]) {
        act(() => { card.dispatchEvent(new KeyboardEvent("keydown", { key: "f", ...keys, bubbles: true })); });
        expect(tools().hidden).toBe(false);
        const input = tools().querySelector("input")!;
        expect(document.activeElement).toBe(input);
        const outerKey = vi.fn();
        document.addEventListener("keydown", outerKey);
        try {
          for (const legacy of [true, false]) {
            ime(input, "Enter", legacy);
            ime(input, "Escape", legacy);
          }
          expect(outerKey).not.toHaveBeenCalled();
          expect(tools().hidden).toBe(false);
        } finally {
          document.removeEventListener("keydown", outerKey);
        }
        act(() => { input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); });
        expect(tools().hidden).toBe(true);
        expect(document.activeElement).toBe(button);
        expect(close).not.toHaveBeenCalled();
      }
      act(() => button.click());
      const switching = { ...state, snapshot: null, frontendEpoch: 2, phase: "resolving" as const };
      show(switching);
      expect(card.dataset.previewDeferProgress).toBe("true");
      expect(card.querySelector("pre")).toBeNull();
      act(() => vi.advanceTimersByTime(100));
      show({ ...state, frontendEpoch: 2 });
      expect(tools().hidden).toBe(true);
      show({ ...switching, frontendEpoch: 3 });
      act(() => vi.advanceTimersByTime(100));
      expect(card.dataset.previewDeferProgress).toBe("true");
      act(() => vi.advanceTimersByTime(100));
      expect(card.dataset.previewDeferProgress).toBeUndefined();
      expect(card.querySelector("[data-preview-progress]")).not.toBeNull();
    } finally {
      act(() => root.unmount());
      container.remove();
      hostHarness.value = null;
      vi.useRealTimers();
    }
  });

  it("keeps keyboard navigation working after a mouse press disables both sibling buttons", async () => {
    const moveSibling = vi.fn(async () => true);
    const container = document.body.appendChild(document.createElement("div"));
    const root = createRoot(container);
    const state: PreviewExperienceState = {
      ...previewState("floating"), phase: "resolving", snapshot: null,
      navigation: {source: source.source, generation: source.generation, currentKey: source.key,
        currentIndex: 1, loadedCount: 3, previousAvailable: true, nextAvailable: true, hasMore: true}
    };
    hostHarness.t = makeTranslator("zh");
    const controller = {moveSibling};
    hostHarness.value = {controller, state};
    try {
      await act(async () => root.render(createElement(ZenFloatingQuickPreview)));
      const next = container.querySelector<HTMLButtonElement>('[data-preview-navigation="next"]')!;
      const card = container.querySelector("[data-preview-card]");
      expect(card?.textContent).toContain("已加载 3 项");
      expect(card?.querySelector(".zc-quick-preview-title-meta")?.textContent).toContain("第 2 项，已加载 3 项");
      next.focus();
      next.click();
      expect(moveSibling).toHaveBeenLastCalledWith("next");
      hostHarness.value = {controller, state: {...state, navigationBusy: true}};
      await act(async () => root.render(createElement(ZenFloatingQuickPreview)));
      expect(next.disabled).toBe(true);
      expect(document.activeElement).toBe(card);
      hostHarness.value = {controller, state};
      await act(async () => root.render(createElement(ZenFloatingQuickPreview)));
      document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", {key: "ArrowLeft", bubbles: true}));
      expect(moveSibling).toHaveBeenLastCalledWith("previous");
      hostHarness.value = {controller, state: {...state, navigation: null, awaitingSibling: true}};
      await act(async () => root.render(createElement(ZenFloatingQuickPreview)));
      document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", {key: "ArrowRight", bubbles: true}));
      expect(moveSibling).toHaveBeenLastCalledWith("next");
    } finally {
      act(() => root.unmount());
      container.remove();
      hostHarness.value = null;
    }
  });

  it("keeps W3-10 source attributes on the inner Floating and Pinned card", async () => {
    hostHarness.t = makeTranslator("en");

    for (const [host, Component] of [
      ["floating", ZenFloatingQuickPreview],
      ["pinned", ZenPinnedPreview]
    ] as const) {
      const container = document.body.appendChild(document.createElement("div"));
      let root: Root | undefined = createRoot(container);
      hostHarness.value = { controller: {
        requestPreviewAsset: vi.fn(() => Promise.resolve({ mediaType: "image/png", bytes: new Uint8Array([1]) })),
        restoreFocusTarget: vi.fn(() => null),
        updateNativePreviewGeometry: vi.fn(() => Promise.resolve(null))
      }, state: previewState(host) };
      try {
        await act(async () => root?.render(createElement(Component)));
        const hostNode = container.querySelector(`[data-preview-host="zen-${host}"]`);
        const card = hostNode?.querySelector<HTMLElement>('[data-preview-card="true"]');
        expect(hostNode?.hasAttribute("data-preview-identity")).toBe(false);
        expect(hostNode?.hasAttribute("data-preview-source")).toBe(false);
        expect(card?.getAttribute("data-preview-identity")).toBe(source.previewSource.kind === "managed" ? source.previewSource.fileId : "none");
        expect(card?.getAttribute("data-preview-source")).toBe("library");
      } finally {
        act(() => root?.unmount());
        root = undefined;
        container.remove();
      }
    }
  });

  it("renders controller-owned Details state through Pin, Unpin, source changes, and reopen", async () => {
    const controller = {
      close: vi.fn(() => true),
      pin: vi.fn(() => Promise.resolve(true)),
      unpin: vi.fn(() => Promise.resolve(true)),
      setDetailsOpen: vi.fn(),
      requestPreviewAsset: vi.fn(() => Promise.resolve({ mediaType: "image/png", bytes: new Uint8Array([1]) })),
      restoreFocusTarget: vi.fn(() => null),
      updateNativePreviewGeometry: vi.fn(() => Promise.resolve(null))
    };
    const sourceB: PreviewSourceProjection = {
      ...source,
      key: "library:query:1:preview-w608-host-b",
      displayName: "preview-w608-host-b.png"
    };
    const errorState = (host: "floating" | "pinned", detailsOpen: boolean, sourceValue = source): PreviewExperienceState => ({
      ...previewState(host),
      source: sourceValue,
      detailsOpen,
      phase: "error",
      snapshot: null
    });
    hostHarness.t = makeTranslator("en");
    hostHarness.value = { controller, state: errorState("floating", false) };
    const container = document.body.appendChild(document.createElement("div"));
    let root: Root | undefined = createRoot(container);
    try {
      await act(async () => root?.render(createElement(ZenFloatingQuickPreview)));
      expect(container.querySelector('[data-preview-details-open="false"]')).not.toBeNull();

      await act(async () => {
        container.querySelector<HTMLElement>('[data-preview-details-toggle="true"]')?.click();
        await Promise.resolve();
      });
      expect(controller.setDetailsOpen).toHaveBeenCalledWith(true);

      hostHarness.value = { controller, state: errorState("pinned", true) };
      await act(async () => root?.render(createElement(ZenPinnedPreview)));
      expect(container.querySelector('[data-preview-details-open="true"]')).not.toBeNull();

      hostHarness.value = { controller, state: errorState("floating", true) };
      await act(async () => root?.render(createElement(ZenFloatingQuickPreview)));
      expect(container.querySelector('[data-preview-details-open="true"]')).not.toBeNull();

      hostHarness.value = { controller, state: errorState("floating", false, sourceB) };
      await act(async () => root?.render(createElement(ZenFloatingQuickPreview)));
      expect(container.querySelector('[data-preview-details-open="false"]')).not.toBeNull();

      hostHarness.value = { controller, state: {
        ...errorState("floating", true),
        visible: false,
        host: null,
        phase: "closed",
        source: null,
        snapshot: null,
        previewId: null
      } };
      await act(async () => root?.render(createElement(ZenFloatingQuickPreview)));
      expect(container.querySelector('[data-preview-card="true"]')).toBeNull();

      hostHarness.value = { controller, state: errorState("floating", false) };
      await act(async () => root?.render(createElement(ZenFloatingQuickPreview)));
      expect(container.querySelector('[data-preview-details-open="false"]')).not.toBeNull();
    } finally {
      act(() => root?.unmount());
      root = undefined;
      container.remove();
      hostHarness.value = null;
    }
  });

  it("renders Reveal only inside Details when the existing capability allows it", async () => {
    const controller = {
      close: vi.fn(() => true),
      pin: vi.fn(() => Promise.resolve(true)),
      unpin: vi.fn(() => Promise.resolve(true)),
      setDetailsOpen: vi.fn(),
      requestPreviewAsset: vi.fn(() => Promise.resolve({ mediaType: "image/png", bytes: new Uint8Array([1]) })),
      restoreFocusTarget: vi.fn(() => null),
      updateNativePreviewGeometry: vi.fn(() => Promise.resolve(null))
    };
    const revealCapabilities = { ...capabilities, canReveal: true };
    const revealSnapshot = { ...imageSnapshot("zen_floating"), effectiveCapabilities: revealCapabilities };
    hostHarness.t = makeTranslator("en");
    hostHarness.value = { controller, state: {
      ...previewState("floating"),
      detailsOpen: true,
      snapshot: revealSnapshot
    } };
    const container = document.body.appendChild(document.createElement("div"));
    let root: Root | undefined = createRoot(container);
    try {
      await act(async () => root?.render(createElement(ZenFloatingQuickPreview)));
      expect(container.querySelector('[data-preview-reveal="true"]')).not.toBeNull();
      expect(container.querySelector(".zc-quick-preview-footer")).toBeNull();

      hostHarness.value = { controller, state: {
        ...previewState("floating"),
        detailsOpen: true
      } };
      await act(async () => root?.render(createElement(ZenFloatingQuickPreview)));
      expect(container.querySelector('[data-preview-reveal="true"]')).toBeNull();
    } finally {
      act(() => root?.unmount());
      root = undefined;
      container.remove();
      hostHarness.value = null;
    }
  });

  it("keeps Floating and Pinned content state and announcements loading until image load", async () => {
    const originalCreateObjectURL = URL.createObjectURL;
    const originalRevokeObjectURL = URL.revokeObjectURL;
    const originalWindowImage = window.Image;
    Object.defineProperty(URL, "createObjectURL", { configurable: true, value: vi.fn(() => "blob:w608-host-image") });
    Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: vi.fn() });
    hostHarness.t = makeTranslator("en");

    try {
      for (const [host, Component] of [
        ["floating", ZenFloatingQuickPreview],
        ["pinned", ZenPinnedPreview]
      ] as const) {
        const pending = deferred<PreviewAssetArtifact>();
        const controller = {
          close: vi.fn(() => true),
          pin: vi.fn(() => Promise.resolve(true)),
          requestPreviewAsset: vi.fn(() => pending.promise),
          restoreFocusTarget: vi.fn(() => null),
          updateNativePreviewGeometry: vi.fn(() => Promise.resolve(null))
        };
        hostHarness.value = { controller, state: previewState(host) };
        let preloader: ControlledImage | null = null;
        class ControlledImage {
          onload: (() => void) | null = null;
          onerror: (() => void) | null = null;
          src = "";
          constructor() {
            preloader = this;
          }
        }
        vi.stubGlobal("Image", ControlledImage);
        Object.defineProperty(window, "Image", { configurable: true, value: ControlledImage });
        const container = document.body.appendChild(document.createElement("div"));
        let root: Root | undefined = createRoot(container);
        try {
          await act(async () => root?.render(createElement(Component)));
          await settle();
          expect(container.querySelector('[data-preview-content-state="loading"]')).not.toBeNull();
          expect(container.querySelector('[data-preview-state-announcement="true"]')?.textContent)
            .toBe("Preparing preview");
          expect(container.querySelector('[data-preview-image-loading="true"]')).not.toBeNull();

          pending.resolve({ mediaType: "image/png", bytes: new Uint8Array([137, 80, 78, 71]) });
          await settle();
          expect(container.querySelector('[data-preview-content-state="loading"]')).not.toBeNull();

          await act(async () => {
            preloader?.onload?.();
            await Promise.resolve();
          });
          expect(container.querySelector('[data-preview-content-state="ready"]')).not.toBeNull();
          expect(container.querySelector('[data-preview-state-announcement="true"]')?.textContent)
            .toBe("Preview content ready");
        } finally {
          act(() => root?.unmount());
          root = undefined;
          container.remove();
        }
      }
    } finally {
      hostHarness.value = null;
      if (originalCreateObjectURL === undefined) Reflect.deleteProperty(URL, "createObjectURL");
      else Object.defineProperty(URL, "createObjectURL", { configurable: true, value: originalCreateObjectURL });
      if (originalRevokeObjectURL === undefined) Reflect.deleteProperty(URL, "revokeObjectURL");
      else Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: originalRevokeObjectURL });
      Object.defineProperty(window, "Image", { configurable: true, value: originalWindowImage });
    }
  });

  it("keeps the pinned positioning layer non-modal and ignores outside presses", async () => {
    const close = vi.fn(() => true);
    const controller = {
      close,
      pin: vi.fn(() => Promise.resolve(true)),
      unpin: vi.fn(() => Promise.resolve(true)),
      requestPreviewAsset: vi.fn(() => Promise.resolve({ mediaType: "image/png", bytes: new Uint8Array([1]) })),
      restoreFocusTarget: vi.fn(() => null),
      updateNativePreviewGeometry: vi.fn(() => Promise.resolve(null))
    };
    hostHarness.t = makeTranslator("en");
    hostHarness.value = { controller, state: previewState("pinned") };
    const container = document.body.appendChild(document.createElement("div"));
    let root: Root | undefined = createRoot(container);
    try {
      await act(async () => root?.render(createElement(ZenPinnedPreview)));
      const backdrop = container.querySelector<HTMLElement>('[data-preview-host="zen-pinned"]');
      const card = container.querySelector<HTMLElement>('[data-preview-card="true"]');
      expect(backdrop?.className).toContain("zc-quick-preview-pinned-backdrop");
      expect(backdrop?.className).toContain("zc-quick-preview-backdrop");
      expect(card).not.toBeNull();
      await act(async () => {
        backdrop?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
        await Promise.resolve();
      });
      expect(close).not.toHaveBeenCalled();
    } finally {
      act(() => root?.unmount());
      root = undefined;
      container.remove();
      hostHarness.value = null;
    }
  });
});

afterEach(() => {
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});
