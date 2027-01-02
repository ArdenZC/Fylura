// @vitest-environment happy-dom

import { StrictMode, act, createElement, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ModalPortal, resetModalInfrastructureForTests } from "../src/components/modal/ModalPortal";
import { ChromeProvider, type ChromeContextValue } from "../src/contexts/AppContexts";
import { makeTranslator } from "../src/i18n";
import { emptyStats, useManagedScope } from "../src/store/managedScope";
import {
  cloneFileQuerySpec,
  defaultFileLibraryQuerySpec,
  useFileLibraryInspectorStore,
  useFileLibraryQueryStore,
  useFileLibraryResultStore,
  useFileLibrarySavedViewStore,
  useFileLibrarySelectionStore,
  useFileLibraryTagStore
} from "../src/store/useFileLibraryV2Store";
import type { FileLibraryDetail, FileQueryRequestV2, FileQueryResponseV2, FileQuerySpecV2, LibrarySelectionV1, ResolveFileLibraryExactCountResponseV2 } from "../src/types/domain";
import { ManagedLibraryFixture } from "./managedLibraryFixture";

const api = vi.hoisted(() => ({
  query: vi.fn(),
  exactCount: vi.fn(),
  listTags: vi.fn(),
  listViews: vi.fn(),
  listRoots: vi.fn(),
  getDetail: vi.fn(),
  getPolicy: vi.fn()
}));

vi.mock("../src/api/tauriApi", () => ({
  tauriApi: {
    getStatsSummary: vi.fn(async () => ({ ...emptyStats, lastScannedAt: "2026-07-29T00:00:00Z" })),
    queryFileLibraryV2: api.query,
    resolveFileLibraryExactCountV2: api.exactCount,
    listUserTags: api.listTags,
    listLibrarySavedViews: api.listViews,
    listScanRoots: api.listRoots,
    getFileLibraryDetail: api.getDetail,
    getContentScopePolicy: api.getPolicy,
    getFileLibrarySelectionSummary: vi.fn(),
    revealFileLibraryEntry: vi.fn(),
    mutateFileUserTags: vi.fn()
  }
}));

vi.mock("../src/views/cleanup/duplicates/DuplicateGroupsPanel", () => ({
  DuplicateGroupsPanel: () => null
}));

vi.mock("../src/views/fileLibrary/library/ContentUnderstandingSheet", () => ({
  ContentUnderstandingSheet: ({ open, detail, onClose, restoreFocus, onRefreshAuthoritativeContentState }: { restoreFocus: () => HTMLElement | null; open: boolean; detail: FileLibraryDetail; onClose: () => void; onRefreshAuthoritativeContentState: () => Promise<unknown> }) => {
    const [outcome, setOutcome] = useState<string | null>(null);
    if (!open) return null;
    return createElement(ModalPortal, { onEscape: onClose, restoreFocus, children: createElement("div", { "data-content-sheet-id": detail.id },
      createElement("button", { type: "button", onClick: () => void onRefreshAuthoritativeContentState().then((result) => setOutcome((result as { status?: string } | undefined)?.status ?? "unknown")).catch(() => setOutcome("rejected")) }, "Refresh content"),
      createElement("button", { type: "button", onClick: onClose }, "Close content"),
      outcome ? createElement("output", { "data-content-refresh-outcome": outcome }, outcome) : null) });
  },
  contentStatusLabel: (status: string) => status,
  contentPolicyLabel: (policy: string) => policy
}));

const chrome = {
  t: makeTranslator("en"),
  language: "en",
  view: "library",
  setView: vi.fn(),
  onError: vi.fn()
} as unknown as ChromeContextValue;

let container: HTMLDivElement;
let root: Root;
const nativeClientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const nativeClientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");
const nativeOffsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
const nativeOffsetWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");

function response(request: FileQueryRequestV2, overrides: Partial<FileQueryResponseV2> = {}): FileQueryResponseV2 {
  return {
    version: 2,
    requestId: request.requestId,
    queryFingerprint: `fp-${JSON.stringify(request.query).length}`,
    snapshotRevision: 7,
    files: [{
      id: "file-one",
      name: "one.txt",
      extension: "txt",
      displayDirectory: "C:/Data",
      size: 1,
      modifiedAt: 2,
      createdAt: 1,
      isDirectory: false,
      fileType: "Document",
      purpose: "Work",
      lifecycle: "Active",
      risk: "Normal",
      confidence: 0.9,
      isDuplicate: false,
      requiresReview: false,
      isStale: false,
      tags: [],
      tagCount: 0
    }],
    totalCount: 1,
    countState: "exact",
    countToken: null,
    nextCursor: null,
    hasMore: false,
    resultState: "complete",
    scopeHealth: { state: "healthy", roots: [], invalidReferences: [], message: null },
    ...overrides
  };
}

function detail(id: string, name: string): FileLibraryDetail {
  return {
    id,
    name,
    path: `C:/Data/${name}`,
    directory: "C:/Data",
    extension: "txt",
    size: 1,
    modifiedAt: 2,
    createdAt: 1,
    isDirectory: false,
    fileType: "Document",
    purpose: "Work",
    lifecycle: "Active",
    context: "notes",
    risk: "Normal",
    confidence: 0.9,
    classificationStatus: "classified",
    classificationReason: "rule",
    matchedRules: [],
    suggestedAction: "Keep",
    suggestedTargetPath: `C:/Data/${name}`,
    suggestedName: name,
    isDuplicate: false,
    requiresReview: false,
    isStale: false,
    lastSeenAt: 2,
    scanRootId: "root-one",
    scanRootName: "Data",
    scopeHealth: "healthy",
    duplicateGroupId: null,
    duplicateGroupSize: 0,
    tags: [],
    activeFindings: [],
    safeActions: [],
    revision: 1,
    contentStatus: "ready",
    contentPolicy: "enabled",
    contentSummary: `${name} summary`,
    contentKeywords: [name],
    contentLanguage: "en",
    contentProvenance: "local",
    contentTruncated: false,
    contentTextRetained: false,
    contentRevision: 1
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

async function flushFocus() {
  await act(async () => {
    await new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
  });
}

function inspectorPreviewButton() {
  return [...document.querySelectorAll<HTMLButtonElement>("button")]
    .find((button) => button.textContent === chrome.t("libraryPreview")) ?? null;
}

function previewDialog() {
  return document.querySelector<HTMLElement>('[data-preview-host="zen-floating"]');
}

function previewCloseButton() {
  return previewDialog()?.querySelector<HTMLButtonElement>('button[aria-label="'+ chrome.t("libraryPreviewClose") +'"]') ?? null;
}

beforeEach(() => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.clearAllMocks();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, value: 600 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, value: 800 });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, value: 600 });
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", { configurable: true, value: 800 });
  api.query.mockReset().mockImplementation(async (request: FileQueryRequestV2) => response(request));
  api.exactCount.mockReset();
  api.listTags.mockReset().mockResolvedValue([]);
  api.listViews.mockReset().mockResolvedValue([]);
  api.listRoots.mockReset().mockResolvedValue([{ id: "root-one", normalizedPath: "C:/Data" }]);
  api.getDetail.mockReset();
  api.getPolicy.mockReset().mockResolvedValue(null);
  useManagedScope.setState({ scope: { kind: "all" } });
  useFileLibraryQueryStore.setState({
    spec: cloneFileQuerySpec(defaultFileLibraryQuerySpec),
    fingerprint: null,
    snapshotRevision: null,
    scopeHealth: null
  });
  useFileLibraryResultStore.getState().clear();
  useFileLibrarySelectionStore.getState().clear();
  useFileLibraryInspectorStore.setState({ detail: null, selectionSummary: null, selectedId: null, requestEpoch: 0, isLoading: false, error: null });
  useFileLibraryTagStore.setState({ tags: [], isLoading: false, error: null });
  useFileLibraryQueryStore.getState().setActiveViewId(null);
  useFileLibrarySavedViewStore.setState({ views: [], isLoading: false, error: null });
});

afterEach(() => {
  act(() => root.unmount());
  resetModalInfrastructureForTests();
  container.remove();
  if (nativeClientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", nativeClientHeight);
  else delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
  if (nativeClientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", nativeClientWidth);
  else delete (HTMLElement.prototype as { clientWidth?: number }).clientWidth;
  if (nativeOffsetHeight) Object.defineProperty(HTMLElement.prototype, "offsetHeight", nativeOffsetHeight);
  else delete (HTMLElement.prototype as { offsetHeight?: number }).offsetHeight;
  if (nativeOffsetWidth) Object.defineProperty(HTMLElement.prototype, "offsetWidth", nativeOffsetWidth);
  else delete (HTMLElement.prototype as { offsetWidth?: number }).offsetWidth;
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = false;
});

describe("Task 06 File Library handoff interactions", () => {
  it("shows a nonempty query page while its exact count is deferred", async () => {
    const count = deferred<ResolveFileLibraryExactCountResponseV2>();
    useFileLibraryQueryStore.getState().setSpec({ ...defaultFileLibraryQuerySpec, text: "one" });
    api.query.mockImplementation(async (request: FileQueryRequestV2) => response(request, {
      queryFingerprint: "matching", totalCount: null, countState: "deferred", countToken: "pending"
    }));
    api.exactCount.mockReturnValue(count.promise);
    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    expect(api.exactCount).toHaveBeenCalledWith(expect.objectContaining({ countToken: "pending" }));
    expect(container.querySelector('[data-library-row="file-one"]')).not.toBeNull();
    expect(container.textContent).not.toContain(chrome.t("libraryNoSearchTitle"));
    expect(container.querySelector(".shared-file-list-select-all")?.getAttribute("aria-label")).toBe(chrome.t("librarySelectAllMatching"));
    await act(async () => count.resolve({
      version: 2, requestId: api.exactCount.mock.calls[0][0].requestId,
      queryFingerprint: "matching", snapshotRevision: 7, totalCount: 1, countState: "exact"
    }));
    expect(container.querySelector(".shared-file-list-select-all")?.getAttribute("aria-label")).toBe(chrome.t("statusSelectAllMatching").replace("{count}", "1"));
    expect(container.querySelector('[data-library-row="file-one"]')).not.toBeNull();
  });

  it("keeps the empty search guidance for an exact zero", async () => {
    useFileLibraryQueryStore.getState().setSpec({ ...defaultFileLibraryQuerySpec, text: "missing" });
    api.query.mockImplementation(async (request: FileQueryRequestV2) => response(request, {
      totalCount: 0, files: [], resultState: "empty"
    }));
    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    expect(container.textContent).toContain(chrome.t("libraryNoSearchTitle"));
    expect(container.querySelector('[data-library-row]')).toBeNull();
    expect(api.exactCount).not.toHaveBeenCalled();
  });

  it("clears the executable previous scope when root resolution fails and retries the same scope", async () => {
    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledTimes(1));
    api.listRoots.mockRejectedValueOnce(new Error("roots unavailable"));
    await act(async () => {
      useFileLibrarySelectionStore.getState().setExplicit(["old-file"], "old-file");
      useManagedScope.setState({ scope: { kind: "roots", roots: ["C:/Data"] } });
    });
    await vi.waitFor(() => expect(useFileLibrarySelectionStore.getState().selection).toBeNull());
    expect(useFileLibraryResultStore.getState().files).toEqual([]);
    expect(useFileLibraryQueryStore.getState().spec.scope).toEqual({ kind: "roots", scanRootIds: [] });
    expect(api.query).toHaveBeenCalledTimes(1);
    const retry = [...container.querySelectorAll("button")].find((button) => button.textContent === chrome.t("libraryRetry"));
    expect(retry).toBeDefined();
    await act(async () => retry!.click());
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledTimes(2));
    expect(useFileLibraryQueryStore.getState().spec.scope).toEqual({ kind: "roots", scanRootIds: ["root-one"] });
  });

  it("mounts Library Mode in Strict Mode and issues one request for each committed query intent", async () => {
    await act(async () => {
      root.render(createElement(StrictMode, null, createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    });
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledTimes(1));

    await act(async () => useFileLibraryQueryStore.getState().setSpec({
      ...useFileLibraryQueryStore.getState().spec,
      filters: { ...useFileLibraryQueryStore.getState().spec.filters, review: "only" }
    }));
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledTimes(2));

    await act(async () => useFileLibraryQueryStore.getState().setSpec({
      ...useFileLibraryQueryStore.getState().spec,
      sort: { kind: "name", direction: "asc" }
    }));
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledTimes(3));

    await act(async () => {
      useFileLibraryQueryStore.getState().setActiveViewId("view-one");
      useFileLibrarySavedViewStore.setState({
        views: [{
          id: "view-one",
          displayName: "View one",
          query: { ...cloneFileQuerySpec(defaultFileLibraryQuerySpec), filters: { ...defaultFileLibraryQuerySpec.filters, duplicate: "only" } },
          queryFingerprint: "saved",
          position: 0,
          createdAt: 1,
          updatedAt: 1,
          revision: 1,
          invalidReferences: []
        }]
      });
    });
    const select = document.querySelector<HTMLSelectElement>('select[aria-label="Saved Views"]')!;
    await act(async () => {
      select.value = "view-one";
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledTimes(4));

    const searchInput = document.querySelector<HTMLInputElement>('input[aria-label="Search the File Library"]')!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(searchInput, "report");
      searchInput.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: "report" }));
    });
    await new Promise((resolve) => setTimeout(resolve, 340));
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledTimes(5));
    expect(api.query).toHaveBeenCalledTimes(5);
  });

  it("publishes only the latest response and preserves rows on snapshot expiry", async () => {
    const oldResult = deferred<FileQueryResponseV2>();
    const newResult = deferred<FileQueryResponseV2>();
    api.query
      .mockImplementationOnce(() => oldResult.promise)
      .mockImplementationOnce(() => newResult.promise);
    const oldSpec: FileQuerySpecV2 = { ...cloneFileQuerySpec(defaultFileLibraryQuerySpec), text: "old" };
    const newSpec: FileQuerySpecV2 = { ...cloneFileQuerySpec(defaultFileLibraryQuerySpec), text: "new" };
    const oldLoad = useFileLibraryResultStore.getState().loadFirstPage(oldSpec);
    const newLoad = useFileLibraryResultStore.getState().loadFirstPage(newSpec);
    newResult.resolve(response({ version: 2, requestId: "new", query: newSpec, pageSize: 50, cursor: null }, {
      files: [{ ...response({ version: 2, requestId: "new", query: newSpec, pageSize: 50 }).files[0], id: "new-file", name: "new.txt" }]
    }));
    await newLoad;
    oldResult.resolve(response({ version: 2, requestId: "old", query: oldSpec, pageSize: 50, cursor: null }, {
      files: [{ ...response({ version: 2, requestId: "old", query: oldSpec, pageSize: 50 }).files[0], id: "old-file", name: "old.txt" }]
    }));
    await oldLoad;
    expect(useFileLibraryResultStore.getState().files.map((file) => file.id)).toEqual(["new-file"]);

    useFileLibraryQueryStore.setState({ fingerprint: "fp", snapshotRevision: 7 });
    useFileLibrarySelectionStore.setState({
      selection: {
        kind: "all_matching",
        query: newSpec,
        queryFingerprint: "fp",
        snapshotRevision: 7,
        excludedFileIds: []
      }
    });
    useFileLibraryResultStore.setState({ nextCursor: "cursor", hasMore: true });
    api.query.mockRejectedValueOnce(new Error("library_snapshot_expired"));
    await useFileLibraryResultStore.getState().loadNextPage();
    expect(useFileLibraryResultStore.getState().files.map((file) => file.id)).toEqual(["new-file"]);
    expect(useFileLibraryResultStore.getState().resultState).toBe("snapshot_expired");
    expect(useFileLibrarySelectionStore.getState().selection).toBeNull();
  });

  it("converts an explicit multi-selection to one file before opening Content Understanding", async () => {
    const fileA = detail("file-one", "one.txt");
    const fileB = detail("file-two", "two.txt");
    api.query.mockImplementation(async (request: FileQueryRequestV2) => {
      const base = response(request);
      return { ...base, files: [base.files[0], { ...base.files[0], id: fileB.id, name: fileB.name }], totalCount: 2 };
    });
    api.getDetail.mockImplementation((fileId: string) => Promise.resolve(fileId === fileB.id ? fileB : fileA));

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    await act(async () => useFileLibrarySelectionStore.setState({ selection: { kind: "explicit", fileIds: [fileA.id, fileB.id] } as LibrarySelectionV1, focusedId: fileA.id, anchorIndex: 0 }));
    const rowA = document.querySelector<HTMLElement>('[data-library-row="file-one"]');
    await act(async () => rowA?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));
    const contentMenuItem = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Open Content Understanding"));
    expect(contentMenuItem).toBeDefined();
    await act(async () => contentMenuItem?.click());

    await vi.waitFor(() => expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull());
    expect(useFileLibrarySelectionStore.getState().selection).toEqual({ kind: "explicit", fileIds: [fileA.id] });
    expect(api.getDetail).toHaveBeenCalledTimes(1);
  });

  it("converts an all-matching selection to one file before opening Content Understanding", async () => {
    const fileA = detail("file-one", "one.txt");
    const fileB = detail("file-two", "two.txt");
    api.query.mockImplementation(async (request: FileQueryRequestV2) => {
      const base = response(request);
      return { ...base, files: [base.files[0], { ...base.files[0], id: fileB.id, name: fileB.name }], totalCount: 2 };
    });
    api.getDetail.mockImplementation((fileId: string) => Promise.resolve(fileId === fileB.id ? fileB : fileA));

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    useFileLibraryQueryStore.setState({ fingerprint: "fp", snapshotRevision: 7 });
    await act(async () => useFileLibrarySelectionStore.setState({ selection: { kind: "all_matching", query: useFileLibraryQueryStore.getState().spec, queryFingerprint: "fp", snapshotRevision: 7, excludedFileIds: [] } as LibrarySelectionV1, focusedId: fileA.id, anchorIndex: 0 }));
    const rowA = document.querySelector<HTMLElement>('[data-library-row="file-one"]');
    await act(async () => rowA?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));
    const contentMenuItem = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Open Content Understanding"));
    await act(async () => contentMenuItem?.click());

    await vi.waitFor(() => expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull());
    expect(useFileLibrarySelectionStore.getState().selection).toEqual({ kind: "explicit", fileIds: [fileA.id] });
    expect(api.getDetail).toHaveBeenCalledTimes(1);
  });

  it("shows the first Content detail failure in the Inspector and keeps the Content Sheet closed until retry succeeds", async () => {
    const fileA = detail("file-one", "one.txt");
    const failedRequest = deferred<FileLibraryDetail>();
    api.getDetail.mockReturnValueOnce(failedRequest.promise);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const rowA = document.querySelector<HTMLElement>('[data-library-row="file-one"]')!;
    await act(async () => rowA.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));
    const contentMenuItem = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Open Content Understanding"));
    await act(async () => contentMenuItem?.click());
    const rawBackendError = "sqlite_error: C:\\Users\\name\\secret.db internal_code_42 tauri_command=get_file_library_detail";
    failedRequest.reject(new Error(rawBackendError));

    await vi.waitFor(() => expect(chrome.onError).toHaveBeenCalledWith(chrome.t("contentOpenFailed")));
    expect(chrome.onError).not.toHaveBeenCalledWith(rawBackendError);
    expect(useFileLibraryInspectorStore.getState().error).toContain(rawBackendError);
    expect(document.querySelector('[data-content-sheet-id="file-one"]')).toBeNull();
    expect(container.textContent).toContain("Unable to load file details");
    expect(container.textContent).toContain("File details could not be loaded");
    expect(container.textContent).not.toContain("secret.db");
    expect(container.textContent).not.toContain("internal_code_42");
    expect(container.textContent).not.toContain(rawBackendError);
    await flushFocus();
    await vi.waitFor(() => expect(document.activeElement).toBe(document.querySelector<HTMLElement>('[role="listbox"]')));
    const retry = [...document.querySelectorAll<HTMLButtonElement>("button")].find((item) => item.textContent === "Retry details");
    expect(retry).toBeDefined();

    api.getDetail.mockResolvedValueOnce(fileA);
    await act(async () => retry?.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileA.id));
    expect(container.textContent).not.toContain("Unable to load file details");
    expect(document.querySelector('[data-content-sheet-id="file-one"]')).toBeNull();
    const reopenContent = [...document.querySelectorAll<HTMLButtonElement>("button")].find((item) => item.textContent?.includes("Open Content Understanding"));
    await act(async () => reopenContent?.click());
    await vi.waitFor(() => expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull());
  });

  it("deduplicates a Content open against the current mounted Inspector request", async () => {
    const fileA = detail("file-one", "one.txt");
    const pending = deferred<FileLibraryDetail>();
    api.getDetail.mockReturnValue(pending.promise);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const rowA = document.querySelector<HTMLElement>('[data-library-row="file-one"]')!;
    await act(async () => rowA.click());
    await vi.waitFor(() => expect(api.getDetail).toHaveBeenCalledOnce());
    await act(async () => rowA.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));
    const contentMenuItem = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Open Content Understanding"));
    await act(async () => contentMenuItem?.click());
    expect(api.getDetail).toHaveBeenCalledOnce();

    pending.resolve(fileA);
    await vi.waitFor(() => expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull());
    expect(chrome.onError).not.toHaveBeenCalled();
  });

  it("starts A2 for a mounted A to B to A selection and ignores the stale A1 error", async () => {
    const fileA = detail("file-one", "one.txt");
    const fileB = detail("file-two", "two.txt");
    const pendingA1 = deferred<FileLibraryDetail>();
    const pendingB = deferred<FileLibraryDetail>();
    const pendingA2 = deferred<FileLibraryDetail>();
    let aCalls = 0;
    api.query.mockImplementation(async (request: FileQueryRequestV2) => {
      const base = response(request);
      return { ...base, files: [base.files[0], { ...base.files[0], id: fileB.id, name: fileB.name }], totalCount: 2 };
    });
    api.getDetail.mockImplementation((fileId: string) => {
      if (fileId === fileB.id) return pendingB.promise;
      aCalls += 1;
      return aCalls === 1 ? pendingA1.promise : pendingA2.promise;
    });

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-two"]')).not.toBeNull());
    const rowA = document.querySelector<HTMLElement>('[data-library-row="file-one"]')!;
    const rowB = document.querySelector<HTMLElement>('[data-library-row="file-two"]')!;
    await act(async () => rowA.click());
    await vi.waitFor(() => expect(api.getDetail).toHaveBeenCalledWith(fileA.id));
    await act(async () => rowB.click());
    await vi.waitFor(() => expect(api.getDetail).toHaveBeenCalledWith(fileB.id));
    pendingB.resolve(fileB);
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileB.id));
    await act(async () => rowA.click());
    await vi.waitFor(() => expect(api.getDetail).toHaveBeenCalledTimes(3));
    expect(api.getDetail.mock.calls.map(([fileId]) => fileId)).toEqual([fileA.id, fileB.id, fileA.id]);

    pendingA1.reject(new Error("stale A1 failure"));
    pendingA2.resolve(fileA);
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileA.id));
    expect(useFileLibraryInspectorStore.getState().error).toBeNull();
    expect(chrome.onError).not.toHaveBeenCalledWith("stale A1 failure");
    const contentButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((item) => item.textContent?.includes("Open Content Understanding"));
    await act(async () => contentButton?.click());
    await vi.waitFor(() => expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull());
  });

  it("preserves an explicit multi-selection while opening a context menu and viewing suggestions", async () => {
    const fileA = detail("file-one", "one.txt");
    const fileB = detail("file-two", "two.txt");
    api.query.mockImplementation(async (request: FileQueryRequestV2) => {
      const base = response(request);
      return { ...base, files: [base.files[0], { ...base.files[0], id: fileB.id, name: fileB.name }], totalCount: 2 };
    });

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    await act(async () => useFileLibrarySelectionStore.setState({ selection: { kind: "explicit", fileIds: [fileA.id, fileB.id] } as LibrarySelectionV1, focusedId: fileA.id, anchorIndex: 0 }));
    await act(async () => document.querySelector<HTMLElement>('[data-library-row="file-one"]')?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));

    expect(useFileLibrarySelectionStore.getState().selection).toEqual({ kind: "explicit", fileIds: [fileA.id, fileB.id] });
    const suggestions = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes(chrome.t("libraryViewSuggestions")));
    await act(async () => suggestions?.click());

    expect(useFileLibrarySelectionStore.getState().selection).toEqual({ kind: "explicit", fileIds: [fileA.id, fileB.id] });
    expect(chrome.setView).toHaveBeenCalledWith("organize");
  });

  it("preserves an all-matching selection while opening a context menu and viewing suggestions", async () => {
    const fileA = detail("file-one", "one.txt");
    api.query.mockImplementation(async (request: FileQueryRequestV2) => response(request, { totalCount: 10 }));

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    useFileLibraryQueryStore.setState({ fingerprint: "fp", snapshotRevision: 7 });
    const allMatching: LibrarySelectionV1 = { kind: "all_matching", query: useFileLibraryQueryStore.getState().spec, queryFingerprint: "fp", snapshotRevision: 7, excludedFileIds: [] };
    await act(async () => useFileLibrarySelectionStore.setState({ selection: allMatching, focusedId: fileA.id, anchorIndex: 0 }));
    await act(async () => document.querySelector<HTMLElement>('[data-library-row="file-one"]')?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));

    expect(useFileLibrarySelectionStore.getState().selection).toEqual(allMatching);
    const suggestions = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes(chrome.t("libraryViewSuggestions")));
    await act(async () => suggestions?.click());

    expect(useFileLibrarySelectionStore.getState().selection).toEqual(allMatching);
    expect(chrome.setView).toHaveBeenCalledWith("organize");
  });

  it("switches to a single file only when the context target is not selected", async () => {
    const fileA = detail("file-one", "one.txt");
    const fileB = detail("file-two", "two.txt");
    api.query.mockImplementation(async (request: FileQueryRequestV2) => {
      const base = response(request);
      return { ...base, files: [base.files[0], { ...base.files[0], id: fileB.id, name: fileB.name }], totalCount: 2 };
    });

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    await act(async () => useFileLibrarySelectionStore.setState({ selection: { kind: "explicit", fileIds: [fileB.id] } as LibrarySelectionV1, focusedId: fileB.id, anchorIndex: 1 }));
    await act(async () => document.querySelector<HTMLElement>('[data-library-row="file-one"]')?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));

    expect(useFileLibrarySelectionStore.getState().selection).toEqual({ kind: "explicit", fileIds: [fileA.id] });
  });

  it("restores listbox focus after Escape closes a keyboard-opened context menu", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const listbox = document.querySelector<HTMLElement>('[role="listbox"]')!;
    await act(async () => {
      useFileLibrarySelectionStore.setState({ selection: { kind: "explicit", fileIds: [fileA.id] } as LibrarySelectionV1, focusedId: fileA.id, anchorIndex: 0 });
    });
    await act(async () => {
      listbox.focus();
      listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ContextMenu", bubbles: true }));
    });
    const menu = document.querySelector<HTMLElement>('[role="menu"]')!;
    expect(menu).not.toBeNull();
    await act(async () => menu.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    await flushFocus();

    await vi.waitFor(() => expect(document.querySelector('[role="menu"]')).toBeNull());
    await vi.waitFor(() => expect(document.activeElement).toBe(listbox));
  });

  it("restores listbox focus after closing Content Sheet opened from the context menu", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const listbox = document.querySelector<HTMLElement>('[role="listbox"]')!;
    await act(async () => {
      useFileLibrarySelectionStore.setState({ selection: { kind: "explicit", fileIds: [fileA.id] } as LibrarySelectionV1, focusedId: fileA.id, anchorIndex: 0 });
    });
    await act(async () => {
      listbox.focus();
      listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ContextMenu", bubbles: true }));
    });
    const contentMenuItem = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Open Content Understanding"));
    await act(async () => contentMenuItem?.click());
    await vi.waitFor(() => expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull());
    const closeButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Close content");
    await act(async () => closeButton?.click());
    await flushFocus();

    expect(document.querySelector('[data-content-sheet-id="file-one"]')).toBeNull();
    await vi.waitFor(() => expect(document.activeElement).toBe(listbox));
  });

  it("falls back to the current listbox when a saved Content Sheet focus target is removed", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const listbox = document.querySelector<HTMLElement>('[role="listbox"]')!;
    await act(async () => {
      useFileLibrarySelectionStore.setState({ selection: { kind: "explicit", fileIds: [fileA.id] } as LibrarySelectionV1, focusedId: fileA.id, anchorIndex: 0 });
    });
    await act(async () => {
      listbox.focus();
      listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ContextMenu", bubbles: true }));
    });
    const contentMenuItem = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((item) => item.textContent?.includes("Open Content Understanding"));
    await act(async () => contentMenuItem?.click());
    await vi.waitFor(() => expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull());
    const replacement = document.createElement("div");
    replacement.setAttribute("role", "listbox");
    replacement.tabIndex = 0;
    listbox.replaceWith(replacement);
    const closeButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Close content");
    await act(async () => closeButton?.click());
    await flushFocus();

    await vi.waitFor(() => expect(document.activeElement).toBe(replacement));
  });

  it("restores a stable library focus target when clicking outside the context menu", async () => {
    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const listbox = document.querySelector<HTMLElement>('[role="listbox"]')!;
    await act(async () => document.querySelector<HTMLElement>('[data-library-row="file-one"]')?.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));
    expect(document.querySelector('[role="menu"]')).not.toBeNull();
    await act(async () => document.body.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true })));
    await flushFocus();

    await vi.waitFor(() => expect(document.querySelector('[role="menu"]')).toBeNull());
    await vi.waitFor(() => expect(document.activeElement).toBe(listbox));
  });

  it("does not steal focus from Filter, Sort, or search when an outside pointer closes the menu", async () => {
    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const row = document.querySelector<HTMLElement>('[data-library-row="file-one"]')!;
    const targets = [
      document.querySelector<HTMLElement>('button[aria-controls="library-filter-popover"]'),
      document.querySelector<HTMLElement>('button[aria-haspopup="menu"]'),
      document.querySelector<HTMLInputElement>('input[aria-label="Search the File Library"]')
    ];
    for (const target of targets) {
      expect(target).not.toBeNull();
      await act(async () => row.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));
      expect(document.querySelector('[role="menu"]')).not.toBeNull();
      await act(async () => {
        target?.focus();
        target?.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true }));
      });
      await flushFocus();
      await vi.waitFor(() => expect(document.querySelector('[role="menu"]')).toBeNull());
      await vi.waitFor(() => expect(document.activeElement).toBe(target));
    }
  });

  it("reports a real Content refresh failure even when the Inspector no longer owns the file", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const rowA = document.querySelector<HTMLElement>('[data-library-row="file-one"]');
    await act(async () => rowA?.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().selectedId).toBe(fileA.id));
    const contentButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent?.includes("Open Content Understanding"));
    await act(async () => contentButton?.click());
    await vi.waitFor(() => expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull());

    useFileLibraryInspectorStore.setState({ selectedId: null, detail: null, selectionSummary: null, requestEpoch: 9, isLoading: false, error: null });
    api.getDetail.mockRejectedValueOnce(new Error("detail_refresh_failed"));
    const refreshButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Refresh content");
    await act(async () => refreshButton?.click());

    await vi.waitFor(() => expect(document.querySelector<HTMLElement>('[data-content-refresh-outcome]')?.textContent).toBe("failed"));
    expect(chrome.onError).toHaveBeenCalledWith(chrome.t("contentOpenFailed"));
    expect(chrome.onError).not.toHaveBeenCalledWith("detail_refresh_failed");
  });

  it("does not let a delayed content refresh for Inspector A overwrite Inspector B or reopen a closed sheet", async () => {
    const fileA = detail("file-one", "one.txt");
    const fileB = detail("file-two", "two.txt");
    const pendingA = deferred<FileLibraryDetail>();
    let detailACalls = 0;
    api.getDetail.mockImplementation((fileId: string) => {
      if (fileId === fileA.id) {
        detailACalls += 1;
        return detailACalls === 1 ? Promise.resolve(fileA) : pendingA.promise;
      }
      return Promise.resolve(fileB);
    });
    api.getPolicy.mockResolvedValue(null);
    api.query.mockImplementation(async (request: FileQueryRequestV2) => {
      const base = response(request);
      return { ...base, files: [...base.files, { ...base.files[0], id: fileB.id, name: fileB.name }], totalCount: 2 };
    });

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledOnce());
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const rowA = document.querySelector<HTMLElement>('[data-library-row="file-one"]');
    const rowB = document.querySelector<HTMLElement>('[data-library-row="file-two"]');
    expect(rowA).not.toBeNull();
    expect(rowB).not.toBeNull();

    await act(async () => rowA?.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().selectedId).toBe(fileA.id));
    const contentButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent?.includes("Open Content Understanding"));
    expect(contentButton).toBeDefined();
    await act(async () => contentButton?.click());
    expect(document.querySelector('[data-content-sheet-id="file-one"]')).not.toBeNull();

    const refreshButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Refresh content");
    expect(refreshButton).toBeDefined();
    await act(async () => refreshButton?.click());
    const closeButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Close content");
    expect(closeButton).toBeDefined();
    await act(async () => closeButton?.click());
    await act(async () => rowB?.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().selectedId).toBe(fileB.id));
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileB.id));

    pendingA.reject(new Error("stale A refresh failure"));
    await expect(pendingA.promise).rejects.toThrow("stale A refresh failure");
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileB.id));
    expect(useFileLibraryInspectorStore.getState().detail?.name).toBe(fileB.name);
    expect(document.querySelector('[data-content-sheet-id="file-one"]')).toBeNull();
    expect(chrome.onError).not.toHaveBeenCalledWith("stale A refresh failure");
  });

  it("keeps the latest same-file content refresh and Inspector revision", async () => {
    const fileA = detail("file-one", "one.txt");
    const refreshedA2 = { ...fileA, revision: 3, name: "one-revision-3.txt" };
    const refreshedA1 = { ...fileA, revision: 2, name: "one-revision-2.txt" };
    const pendingFirst = deferred<FileLibraryDetail>();
    const pendingSecond = deferred<FileLibraryDetail>();
    let detailACalls = 0;
    api.getDetail.mockImplementation((fileId: string) => {
      if (fileId !== fileA.id) return Promise.resolve(detail("file-two", "two.txt"));
      detailACalls += 1;
      if (detailACalls === 1) return Promise.resolve(fileA);
      return detailACalls === 2 ? pendingFirst.promise : pendingSecond.promise;
    });
    api.query.mockImplementation(async (request: FileQueryRequestV2) => response(request));

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(api.query).toHaveBeenCalledOnce());
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const rowA = document.querySelector<HTMLElement>('[data-library-row="file-one"]');
    await act(async () => rowA?.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().selectedId).toBe(fileA.id));
    const contentButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent?.includes("Open Content Understanding"));
    await act(async () => contentButton?.click());
    expect(api.getDetail).toHaveBeenCalledTimes(1);
    const refreshButton = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Refresh content");
    await act(async () => refreshButton?.click());
    await act(async () => refreshButton?.click());

    pendingSecond.resolve(refreshedA2);
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.revision).toBe(3));
    pendingFirst.resolve(refreshedA1);
    await expect(pendingFirst.promise).resolves.toMatchObject({ revision: 2 });
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.revision).toBe(3));
    expect(useFileLibraryInspectorStore.getState().detail?.name).toBe("one-revision-3.txt");
  });

  it("restores focus to the actual Inspector Preview button after closing", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    await act(async () => document.querySelector<HTMLElement>('[data-library-row="file-one"]')?.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileA.id));

    const trigger = inspectorPreviewButton();
    expect(trigger).not.toBeNull();
    await act(async () => trigger?.click());
    await vi.waitFor(() => expect(previewDialog()).not.toBeNull());
    const close = previewCloseButton();
    expect(close).not.toBeNull();
    await act(async () => close?.click());
    await flushFocus();

    await vi.waitFor(() => expect(document.activeElement).toBe(trigger));
  });

  it("restores focus to the Inspector Preview button after Escape", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    await act(async () => document.querySelector<HTMLElement>('[data-library-row="file-one"]')?.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileA.id));

    const trigger = inspectorPreviewButton();
    expect(trigger).not.toBeNull();
    await act(async () => trigger?.click());
    await vi.waitFor(() => expect(previewDialog()).not.toBeNull());
    await act(async () => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    await flushFocus();

    expect(previewDialog()).toBeNull();
    await vi.waitFor(() => expect(document.activeElement).toBe(trigger));
  });

  it("falls back to the current listbox when the Inspector Preview trigger is removed", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    await act(async () => document.querySelector<HTMLElement>('[data-library-row="file-one"]')?.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileA.id));

    const listbox = document.querySelector<HTMLElement>('[role="listbox"]')!;
    const trigger = inspectorPreviewButton();
    expect(trigger).not.toBeNull();
    await act(async () => trigger?.click());
    await vi.waitFor(() => expect(previewDialog()).not.toBeNull());
    await act(async () => useFileLibrarySelectionStore.getState().clear());
    await vi.waitFor(() => expect(inspectorPreviewButton()).toBeNull());

    await act(async () => previewCloseButton()?.click());
    await flushFocus();

    await vi.waitFor(() => expect(document.activeElement).toBe(listbox));
  });

  it("uses the latest trigger after a row Preview followed by Inspector Preview", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const row = document.querySelector<HTMLElement>('[data-library-row="file-one"]')!;
    await act(async () => row.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true })));
    await vi.waitFor(() => expect(previewDialog()).not.toBeNull());
    await act(async () => previewCloseButton()?.click());
    await flushFocus();

    await act(async () => row.click());
    await vi.waitFor(() => expect(useFileLibraryInspectorStore.getState().detail?.id).toBe(fileA.id));
    const trigger = inspectorPreviewButton();
    expect(trigger).not.toBeNull();
    await act(async () => trigger?.click());
    await vi.waitFor(() => expect(previewDialog()).not.toBeNull());
    await act(async () => previewCloseButton()?.click());
    await flushFocus();

    await vi.waitFor(() => expect(document.activeElement).toBe(trigger));
  });

  it("keeps Context Menu Preview opening and restores to the current listbox", async () => {
    const fileA = detail("file-one", "one.txt");
    api.getDetail.mockResolvedValue(fileA);

    await act(async () => root.render(createElement(ChromeProvider, { value: chrome, children: createElement(ManagedLibraryFixture) })));
    await vi.waitFor(() => expect(document.querySelector('[data-library-row="file-one"]')).not.toBeNull());
    const listbox = document.querySelector<HTMLElement>('[role="listbox"]')!;
    const row = document.querySelector<HTMLElement>('[data-library-row="file-one"]')!;
    await act(async () => row.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 })));
    const previewItem = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')]
      .find((item) => item.textContent === chrome.t("libraryPreview"));
    expect(previewItem).not.toBeNull();
    await act(async () => previewItem?.click());
    await vi.waitFor(() => expect(previewDialog()).not.toBeNull());
    await act(async () => previewCloseButton()?.click());
    await flushFocus();

    await vi.waitFor(() => expect(document.activeElement).toBe(listbox));
  });
});
