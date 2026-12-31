// @vitest-environment happy-dom
import { act, type RefObject } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CommandModal } from "../src/components/CommandModal";
import { searchRuntimeApi as tauriApi } from "../src/api/searchRuntimeApi";
import type { GlobalSearchRequest, GlobalSearchResponse } from "../src/types/domain";
import { globalSearchFeedback } from "../src/components/spotlight/globalSearchFeedback";
import { makeTranslator } from "../src/i18n";

const t = makeTranslator("en");

function setInputValue(input: HTMLInputElement, value: string, composing = false) {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
  const event = new InputEvent("input", { bubbles: true, inputType: "insertText", data: value });
  Object.defineProperty(event, "isComposing", { configurable: true, value: composing });
  Object.defineProperty(event, "keyCode", { configurable: true, value: composing ? 229 : 0 });
  input.dispatchEvent(event);
}

function scopeResponse(request: GlobalSearchRequest, sourceStatus: string): GlobalSearchResponse {
  const ready = sourceStatus === "ready";
  return {
    version: 2, requestId: request.requestId, normalizedQuery: request.query,
    results: [], sourceRevision: `scope-${sourceStatus}`,
    resultState: ready ? "empty" : "pending", collectionComplete: ready,
    sourceHealth: [{ sourceId: "fixture-source", enabled: true, provider: "windows_mft_usn", status: sourceStatus, lastError: null, updatedAt: 1 }],
    indexStatus: { platform: "windows", enabled: true, status: ready ? "ready" : "partial",
      processedEntries: ready ? 1 : 0, collectionComplete: ready, totalEntries: ready ? 1 : 0,
      indexedVolumes: 1, readyVolumes: ready ? 1 : 0, pendingVolumes: ready ? 0 : 1, lastSyncAt: null, lastError: null }
  };
}

it("distinguishes source readiness without declaring unindexed snapshots empty", () => {
  const request = { version: 2 as const, requestId: "readiness", query: "fixture", limit: 20, offset: 0 };
  for (const [status, title] of [
    ["discovered", "globalSearchNotIndexedTitle"], ["indexing", "globalIndexStatusIndexing"],
    ["paused", "globalIndexStatusPaused"], ["rebuild_required", "globalIndexStatusRebuildRequired"],
    ["unavailable", "globalIndexStatusUnavailable"],
    ["permission_required", "globalIndexStatusPermissionRequired"],
    ["error", "globalIndexStatusError"]
  ] as const) {
    const response = scopeResponse(request, status);
    if (status === "permission_required" || status === "error" || status === "unavailable") {
      response.indexStatus.status = status;
    }
    const feedback = globalSearchFeedback(response, t);
    expect(feedback.title).toBe(t(title));
    expect(feedback.title).not.toBe(t("commandNoResultsTitle"));
  }
  expect(globalSearchFeedback(scopeResponse(request, "ready"), t).title).toBe(t("commandNoResultsTitle"));
  for (const [status, title] of [
    ["database_busy", "globalIndexStatusDatabaseBusy"],
    ["service_busy", "globalIndexStatusServiceBusy"]
  ] as const) {
    const busy = scopeResponse(request, status);
    busy.indexStatus.status = status;
    expect(globalSearchFeedback(busy, t).title).toBe(t(title));
  }
  const unverified = scopeResponse(request, "ready");
  unverified.collectionComplete = false;
  unverified.resultState = "pending";
  expect(globalSearchFeedback(unverified, t).description).toBe(t("globalSearchUnverifiedDesc"));
});

describe("mounted CommandModal IME behavior", () => {
  let root: Root | null = null;
  let container: HTMLDivElement;

  beforeEach(() => {
    vi.useFakeTimers();
    // Happy DOM 21 eagerly creates Animation.finished. Cancellation during
    // unmount rejects it even when Motion never observes that native promise.
    // Handle only the expected abort on animations in this mounted fixture;
    // unexpected animation errors and unrelated unhandled rejections still fail.
    const nativeAnimate = Element.prototype.animate;
    vi.spyOn(Element.prototype, "animate").mockImplementation(function (this: Element, keyframes, options) {
      const animation = nativeAnimate.call(this, keyframes, options);
      void animation.finished.catch((error: unknown) => {
        if (!(error instanceof DOMException && error.name === "AbortError")) throw error;
      });
      return animation;
    });
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    container = document.createElement("div");
    document.body.appendChild(container);
  });

  afterEach(() => {
    act(() => root?.unmount());
    root = null;
    container.remove();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it("runs mixed pinyin only on request and keeps the continued scope", async () => {
    const requests = vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async req => scopeResponse(req, "ready"));
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        continuation={{ id: "seed", query: "chongq", filters: { extension: "pdf" } }}
        onClose={vi.fn()} platform="browser" t={t} />);
    });
    const action = () => [...container.querySelectorAll("button")].find(button => button.textContent === t("globalSearchTryPinyin"));
    const tick = () => act(async () => { await vi.advanceTimersByTimeAsync(100); });
    await tick();
    expect(requests.mock.calls[0][0]).toMatchObject({ query: "chongq", filters: { extension: "pdf" }, offset: 0 });
    expect(requests.mock.calls[0][0].filters?.mode).toBeUndefined();
    act(() => action()!.click());
    await tick();
    expect(requests.mock.calls[1][0].filters).toEqual({ extension: "pdf", mode: "pinyin" });
    expect(action()).toBeUndefined();
  });

  it("scans sparse phonetic results only on demand and stops at the next visible page", async () => {
    let release!: () => void;
    let count = 0;
    const requests = vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async req => {
      const n = ++count;
      if (n === 5) await new Promise<void>(resolve => { release = resolve; });
      return { ...scopeResponse(req, "ready"), sourceRevision: "progress-" + n, nextOffset: 0, nextCursor: "window-" + n,
        results: n === 245 ? [{ id: "hit", name: "重庆Lab.txt", path: "C:/重庆Lab.txt", isDirectory: false } as GlobalSearchResponse["results"][number]] : [] };
    });
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        continuation={{ id: "seed", query: "chongq", filters: { mode: "pinyin" } }}
        onClose={vi.fn()} platform="browser" t={t} />);
    });
    const action = (text: string) => [...container.querySelectorAll("button")].find(button => button.textContent === text)!;
    await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    expect(requests).toHaveBeenCalledTimes(4);
    act(() => action(t("globalSearchContinueScan")).click());
    await act(async () => { await vi.advanceTimersByTimeAsync(5); });
    act(() => action(t("globalSearchStopScan")).click());
    await act(async () => { release(); });
    expect(requests).toHaveBeenCalledTimes(5);
    act(() => action(t("globalSearchContinueScan")).click());
    await act(async () => { await vi.advanceTimersByTimeAsync(5); });
    expect(requests).toHaveBeenCalledTimes(245);
    expect(container.textContent).toContain("重庆Lab.txt");
    expect(requests.mock.calls[5][0].cursor).toBe("window-5");
  });

  it("continues only committed standalone input by opaque ID with Shift+Enter", async () => {
    const id = crypto.randomUUID();
    vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async req => ({ ...scopeResponse(req, "ready"), continuationId: id }));
    vi.spyOn(tauriApi, "onSearchWindowState").mockResolvedValue(() => undefined);
    vi.spyOn(tauriApi, "getSearchWindowState").mockResolvedValue({ sessionId: 1, revision: 1, phase: "visible_collapsed" });
    vi.spyOn(tauriApi, "resizeSearchWindow").mockResolvedValue({ sessionId: 1, revision: 2, phase: "visible_expanded" });
    const activation = vi.spyOn(tauriApi, "activateSearchResult").mockResolvedValue();
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        onClose={vi.fn()} platform="win32" standalone t={t} />);
    });
    const input = container.querySelector<HTMLInputElement>('input[role="combobox"]')!;
    const enter = (isComposing: boolean) => input.dispatchEvent(new KeyboardEvent("keydown", {
      key: "Enter", shiftKey: true, isComposing, bubbles: true, cancelable: true
    }));
    act(() => setInputValue(input, "private"));
    await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    act(() => { enter(true); });
    expect(activation).not.toHaveBeenCalled();
    await act(async () => { enter(false); });
    expect(activation).toHaveBeenCalledWith("library", null, expect.objectContaining({ sessionId: 1 }), null, undefined, id);
    expect(JSON.stringify(activation.mock.calls)).not.toContain("private");
  });

  it("offers an explicit local filter only after the global query settles", async () => {
    vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async req => scopeResponse(req, "ready"));
    const close = vi.fn();
    const filter = vi.fn(() => document.createElement("input"));
    act(() => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        onFilterCurrentFolder={filter} onClose={close} platform="browser" t={t} />);
    });
    const action = () => [...document.querySelectorAll("button")].find(button => button.textContent === t("globalSearchFilterFolder"));
    act(() => setInputValue(document.querySelector<HTMLInputElement>('[role="combobox"]')!, "notes.md"));
    expect(action()).toBeUndefined();
    await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    expect(filter).not.toHaveBeenCalled();
    act(() => action()!.click());
    expect(filter).toHaveBeenCalledWith("notes.md");
    expect(close).toHaveBeenCalledOnce();
  });

  it("uses backend offsets, rejects late pages and resets on a new query", async () => {
    let resolveLate!: (response: GlobalSearchResponse) => void;
    const request = vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async (req) => {
      if (req.offset) return new Promise((resolve) => { resolveLate = resolve; });
      return { ...scopeResponse(req, "ready"), nextOffset: req.query === "many" ? 80 : null };
    });
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        onClose={vi.fn()} platform="browser" t={t} />);
    });
    const input = container.querySelector<HTMLInputElement>('input[role="combobox"]')!;
    const tick = () => act(async () => { await vi.advanceTimersByTimeAsync(60); });
    act(() => setInputValue(input, "many"));
    await tick();
    expect(request.mock.calls[0][0]).toMatchObject({ query: "many", limit: 80, offset: 0, cursor: null });
    const next = () => [...container.querySelectorAll("button")].find(button => button.textContent === "Next page");
    act(() => next()!.click());
    await tick();
    const later = request.mock.calls[1][0];
    expect(later).toMatchObject({ query: "many", limit: 80, offset: 80 });
    act(() => setInputValue(input, "other"));
    await tick();
    expect(request.mock.calls[2][0]).toMatchObject({ query: "other", offset: 0 });
    await act(async () => resolveLate({ ...scopeResponse(later, "ready"), nextOffset: 160 }));
    expect(next()).toBeUndefined();
  });

  it("keeps opaque page positions across progress updates and refreshes expired results only on request", async () => {
    const request = vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async req => {
      if (req.cursor === "s3-second") throw new Error("global_search_cursor_stale");
      const response = scopeResponse(req, "ready");
      return {
        ...response,
        sourceRevision: req.cursor ? "index-progress" : "index-initial",
        nextOffset: 0,
        nextCursor: req.cursor === "s3-first" ? "s3-second" : "s3-first"
      };
    });
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        onClose={vi.fn()} platform="browser" t={t} />);
    });
    const input = container.querySelector<HTMLInputElement>('input[role="combobox"]')!;
    const tick = () => act(async () => { await vi.advanceTimersByTimeAsync(60); });
    const click = (text: string) => act(() => {
      [...container.querySelectorAll("button")].find(button => button.textContent === text)!.click();
    });
    act(() => setInputValue(input, "opaque-query"));
    await tick();
    expect(container.textContent).toContain(t("globalSearchPageContinue"));
    click(t("globalSearchNext"));
    await tick();
    expect(request.mock.calls.at(-1)?.[0]).toMatchObject({ cursor: "s3-first", offset: 0 });
    expect(container.textContent).toContain("Page 2");
    click(t("globalSearchPrevious"));
    await tick();
    expect(request.mock.calls.at(-1)?.[0]).toMatchObject({ cursor: null, offset: 0 });
    click(t("globalSearchNext"));
    await tick();
    click(t("globalSearchNext"));
    await tick();
    await tick();
    expect(request.mock.calls.at(-1)?.[0].cursor).toBe("s3-second");
    expect(request).toHaveBeenCalledTimes(5);
    expect(container.textContent).toContain(t("globalSearchRefreshCursor"));
    expect(container.textContent).not.toContain(t("globalSearchNext"));
    click(t("globalSearchRefreshResults"));
    await tick();
    expect(request).toHaveBeenCalledTimes(6);
    expect(request.mock.calls.at(-1)?.[0]).toMatchObject({ query: "opaque-query", cursor: null, offset: 0 });
    expect(document.activeElement).toBe(input);
    expect(container.textContent).not.toContain(t("globalSearchRefreshCursor"));
    expect(container.textContent).toContain("Page 1");
  });

  it("stops an expired automatic scan before its first visible page and keeps the filters for a manual retry", async () => {
    const request = vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async req => {
      if (req.cursor) throw new Error("global_search_cursor_stale");
      return { ...scopeResponse(req, "ready"), nextOffset: 80, nextCursor: "s3-expired" };
    });
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        continuation={{ id: "seed", query: "report", filters: { extension: "pdf" } }}
        onClose={vi.fn()} platform="browser" t={t} />);
    });
    const tick = () => act(async () => { await vi.advanceTimersByTimeAsync(1_000); });
    await tick();
    await tick();
    expect(request).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain(t("globalSearchRefreshCursor"));
    const refresh = [...container.querySelectorAll("button")].find(b => b.textContent === t("globalSearchRefreshResults"))!;
    act(() => refresh.click());
    await tick();
    await tick();
    expect(request).toHaveBeenCalledTimes(4);
    expect(request.mock.calls[2][0]).toMatchObject({ query: "report", filters: { extension: "pdf" }, cursor: null });
    expect(container.textContent).toContain(t("globalSearchRefreshCursor"));
    act(() => setInputValue(container.querySelector<HTMLInputElement>('input[role="combobox"]')!, "other"));
    expect(container.textContent).not.toContain(t("globalSearchRefreshCursor"));
    await tick();
    expect(request.mock.calls[4][0]).toMatchObject({ query: "other", offset: 0, cursor: null });
  });

  it("limits automatic advanced search continuation to three empty windows", async () => {
    let count = 0;
    const request = vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async req => ({
      ...scopeResponse(req, "ready"), nextCursor: req.filters ? String(++count) : null, nextOffset: 0
    }));
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        onClose={vi.fn()} platform="browser" t={t} />);
    });
    await act(async () => container.querySelector<HTMLButtonElement>('button[aria-label="Advanced filters"]')!.click());
    const form = container.querySelector<HTMLFormElement>("#spotlight-filters")!;
    form.querySelector<HTMLInputElement>('[name="extension"]')!.value = "pdf";
    act(() => { form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })); });
    await act(async () => { await vi.advanceTimersByTimeAsync(60); });
    expect(request.mock.calls.filter(([req]) => req.filters).map(([req]) => req.cursor)).toEqual([null, "1", "2", "3"]);
    expect(container.textContent).toContain(t("globalSearchNext"));
  });

  it("submits AND filters without free text, hides denied sources and restores focus", async () => {
    const request = vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async req => {
      const response = scopeResponse(req, "ready");
      response.sourceHealth.push({ ...response.sourceHealth[0], sourceId: "denied", authorized: false });
      return response;
    });
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        onClose={vi.fn()} platform="browser" t={t} />);
    });
    const advanced = container.querySelector<HTMLButtonElement>('button[aria-label="Advanced filters"]')!;
    await act(async () => advanced.click());
    const form = container.querySelector<HTMLFormElement>("#spotlight-filters")!;
    expect(form.querySelector('option[value="denied"]')).toBeNull();
    expect(form.querySelector('option[value="fixture-source"]')).toBeTruthy();
    const field = (name: string) => form.querySelector<HTMLInputElement>(`[name="${name}"]`)!;
    field("name").value = "report";
    field("extension").value = ".pdf";
    field("minSize").value = "5";
    field("maxSize").value = "2";
    field("createdFrom").value = "2026-03-08";
    field("createdTo").value = "2026-03-08";
    const submit = () => act(() => { form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })); });
    submit();
    expect(form.querySelector('[role="alert"]')?.textContent).toBe(t("globalSearchFilterInvalid"));
    expect(request).toHaveBeenCalledTimes(1);
    field("minSize").value = "1";
    submit();
    await act(async () => { await vi.advanceTimersByTimeAsync(60); });
    expect(request.mock.calls.at(-1)?.[0]).toMatchObject({
      query: "", offset: 0, cursor: null,
      filters: { name: "report", extension: "pdf", minSize: 1048576, maxSize: 2097152,
        createdFrom: new Date(2026, 2, 8).getTime() / 1000, createdTo: new Date(2026, 2, 9).getTime() / 1000 - 1 }
    });
    expect(document.activeElement).toBe(container.querySelector('input[role="combobox"]'));
    await act(async () => advanced.click());
    act(() => container.querySelector<HTMLButtonElement>('#spotlight-filters button[type="button"]')!.click());
    expect(container.querySelector("#spotlight-filters")).toBeNull();
    expect(advanced.textContent).toBe(t("globalSearchFilters"));
  });

  it("shows a localized syntax error for an invalid bounded native expression", async () => {
    vi.spyOn(tauriApi, "searchGlobalEntries").mockRejectedValue("global_search_filter_invalid");
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={{ current: null }} setView={vi.fn()} activateFileLibraryFile={vi.fn()}
        onClose={vi.fn()} platform="browser" t={t} />);
    });
    act(() => setInputValue(container.querySelector<HTMLInputElement>('input[role="combobox"]')!, "(:bad"));
    await act(async () => { await vi.advanceTimersByTimeAsync(60); });
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(t("globalSearchFilterSyntax"));
  });

  it("does not query or execute commands during composition, then commits one final value", async () => {
    const searchGlobalEntries = vi.spyOn(tauriApi, "searchGlobalEntries").mockResolvedValue({
      version: 2,
      requestId: "ime-request",
      normalizedQuery: "中",
      results: [],
      indexStatus: {
        platform: "browser",
        enabled: true,
        status: "ready",
        processedEntries: 1,
        collectionComplete: true,
        totalEntries: 1,
        indexedVolumes: 1,
        readyVolumes: 1,
        pendingVolumes: 0,
        lastSyncAt: null,
        lastError: null
      },
      collectionComplete: true,
      resultState: "empty",
      sourceRevision: "ime-source",
      sourceHealth: []
    });
    vi.spyOn(tauriApi, "onSearchWindowState").mockResolvedValue(() => undefined);
    vi.spyOn(tauriApi, "getSearchWindowState").mockResolvedValue({ sessionId: 1, revision: 1, phase: "visible_collapsed" });
    const openGlobalSearchResult = vi.spyOn(tauriApi, "openGlobalSearchResult").mockResolvedValue();
    const revealGlobalSearchResult = vi.spyOn(tauriApi, "revealGlobalSearchResult").mockResolvedValue();
    const activateSearchResult = vi.spyOn(tauriApi, "activateSearchResult").mockResolvedValue();
    const setView = vi.fn();
    const activateFileLibraryFile = vi.fn();
    const onClose = vi.fn();
    const inputRef = { current: null } as RefObject<HTMLInputElement | null>;

    await act(async () => {
      root = createRoot(container);
      root.render(
        <CommandModal
          inputRef={inputRef}
          setView={setView}
          activateFileLibraryFile={activateFileLibraryFile}
          onClose={onClose}
          platform="browser"
          t={t}
          standalone
        />
      );
    });
    const input = container.querySelector<HTMLInputElement>('input[role="combobox"]')!;
    expect(input).toBeTruthy();

    await act(async () => input.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true })));
    for (const value of ["z", "zh", "zhong"]) {
      await act(async () => setInputValue(input, value, true));
    }
    await act(async () => {
      vi.advanceTimersByTime(1_000);
    });
    expect(searchGlobalEntries).not.toHaveBeenCalled();

    for (const key of ["Enter", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"]) {
      await act(async () => input.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })));
    }
    expect(input.getAttribute("aria-activedescendant")).toBeNull();
    expect(openGlobalSearchResult).not.toHaveBeenCalled();
    expect(revealGlobalSearchResult).not.toHaveBeenCalled();
    expect(activateSearchResult).not.toHaveBeenCalled();
    expect(setView).not.toHaveBeenCalled();
    expect(activateFileLibraryFile).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();

    await act(async () => {
      setInputValue(input, "中");
      input.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true }));
    });
    await act(async () => {
      vi.advanceTimersByTime(60);
      await Promise.resolve();
    });

    expect(searchGlobalEntries).toHaveBeenCalledTimes(1);
    expect(searchGlobalEntries.mock.calls[0][0].query).toBe("中");
  });
  it("shows unindexed coverage, refreshes the same query after readiness, and activates only fixture IDs", async () => {
    let sourceStatus = "discovered";
    const query = vi.spyOn(tauriApi, "searchGlobalEntries").mockImplementation(async (request) => {
      const response = scopeResponse(request, sourceStatus);
      if (sourceStatus === "ready") {
        response.resultState = "complete";
        response.results = [{
          id: "owned-fixture-id", volumeId: "fixture-source", platformFileId: "fixture-file", name: "m1-fixture-中文.txt",
          path: "F:/owned-fixture/m1-fixture-中文.txt", extension: "txt", isDirectory: false, size: 1,
          createdAtFs: 1, modifiedAtFs: 1, fileAttributes: 0, isHidden: false, isSystem: false,
          sourceProvider: "windows_mft_usn", managed: false, rank: 0
        }];
      }
      return response;
    });
    vi.spyOn(tauriApi, "onSearchWindowState").mockResolvedValue(() => undefined);
    vi.spyOn(tauriApi, "getSearchWindowState").mockResolvedValue({ sessionId: 1, revision: 1, phase: "visible_collapsed" });
    vi.spyOn(tauriApi, "resizeSearchWindow").mockResolvedValue({ sessionId: 1, revision: 2, phase: "visible_expanded" });
    vi.spyOn(tauriApi, "hideSearchWindow").mockResolvedValue({ sessionId: 1, revision: 3, phase: "hidden" });
    const open = vi.spyOn(tauriApi, "openGlobalSearchResult").mockResolvedValue();
    const reveal = vi.spyOn(tauriApi, "revealGlobalSearchResult").mockResolvedValue();
    const activation = vi.spyOn(tauriApi, "activateSearchResult").mockRejectedValue(new Error("search_navigation_rejected"));
    const inputRef = { current: null } as RefObject<HTMLInputElement | null>;
    await act(async () => {
      root = createRoot(container);
      root.render(<CommandModal inputRef={inputRef} setView={vi.fn()} onClose={vi.fn()} platform="win32" t={t} standalone />);
    });
    const input = container.querySelector<HTMLInputElement>('input[role="combobox"]')!;
    await act(async () => { setInputValue(input, "m1-fixture"); });
    await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    expect(container.textContent).toContain(t("globalSearchNotIndexedTitle"));
    expect(container.textContent).toContain(t("globalSearchNotIndexedDesc"));
    expect(container.textContent).not.toContain(t("commandNoResultsTitle"));
    expect(query).toHaveBeenCalledOnce();
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(query).toHaveBeenCalledOnce();
    sourceStatus = "ready";
    const refresh = [...container.querySelectorAll("button")].find((button) => button.textContent === t("globalSearchRefreshResults"));
    expect(refresh).toBeTruthy();
    await act(async () => { refresh!.click(); });
    await act(async () => { await vi.advanceTimersByTimeAsync(200); });
    await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    expect(container.textContent).toContain("m1-fixture-中文.txt");
    expect(container.textContent).not.toContain(t("globalSearchNotIndexedTitle"));
    expect(query.mock.calls.every(([request]) => request.query === "m1-fixture")).toBe(true);
    expect(query.mock.calls.length).toBeLessThanOrEqual(3);
    const tab = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
    await act(async () => { input.dispatchEvent(tab); });
    expect(tab.defaultPrevented).toBe(false); // At the last result, Tab can reach controls.
    const readyRefresh = [...container.querySelectorAll("button")].find((button) => button.textContent === t("globalSearchRefreshResults"))!;
    const refreshEnter = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
    await act(async () => { readyRefresh.focus(); readyRefresh.dispatchEvent(refreshEnter); });
    expect(refreshEnter.defaultPrevented).toBe(false); // Native button activation, not file navigation.
    expect(open).not.toHaveBeenCalled();
    await act(async () => { input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", ctrlKey: true, bubbles: true })); });
    expect(reveal).toHaveBeenCalledWith("owned-fixture-id");
    await act(async () => { input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); });
    expect(open).toHaveBeenCalledWith("owned-fixture-id");
    const libraryAction = [...container.querySelectorAll("button")].find((button) => button.textContent?.includes(t("globalSearchShowInLibrary")))!;
    expect(libraryAction).toBeTruthy();
    await act(async () => { libraryAction.click(); });
    expect(activation).toHaveBeenCalledWith("library", null, expect.objectContaining({ sessionId: 1 }), null, "owned-fixture-id");
    expect(container.textContent).toContain(t("globalSearchLibraryFailed"));
    expect(input.readOnly).toBe(false);
    expect(Object.keys(tauriApi)).not.toContain("rebuildGlobalIndexSource");
    expect(Object.keys(tauriApi)).not.toContain("setGlobalIndexSourceEnabled");
  });

});
