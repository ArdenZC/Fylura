// @vitest-environment happy-dom

import { act, createElement, useCallback, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { tauriApi } from "../src/api/tauriApi";
import { makeTranslator } from "../src/i18n";
import type { AIProductFeatureReadiness, AIProviderMode, ContentPreview, ContentScopePolicy, FileLibraryDetail } from "../src/types/domain";
import { resetModalInfrastructureForTests } from "../src/components/modal/ModalPortal";
import { ContentSearchPanel } from "../src/views/fileLibrary/library/ContentSearchPanel";
import { ContentUnderstandingSheet, type ContentRefreshResult } from "../src/views/fileLibrary/library/ContentUnderstandingSheet";

const t = makeTranslator("zh");
let root: Root;
let container: HTMLDivElement;

const policy: ContentScopePolicy = {
  rootId: "root-content",
  rootRevision: 4,
  enabled: true,
  extractorFamilies: ["plain_text"],
  maxBytes: 1024,
  maxChars: 1024,
  maxPages: 10,
  maxRows: 10,
  rawRetentionMode: "none",
  rawRetentionChars: 0,
  localAllowed: true,
  cloudAllowed: false,
  policyRevision: 2,
  updatedAt: 1
};

function detail(overrides: Partial<FileLibraryDetail> = {}): FileLibraryDetail {
  return {
    id: "file-content",
    name: "notes.txt",
    path: "C:/Root/notes.txt",
    directory: "C:/Root",
    extension: "txt",
    size: 100,
    modifiedAt: 1,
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
    suggestedTargetPath: "C:/Root/notes.txt",
    suggestedName: "notes.txt",
    isDuplicate: false,
    requiresReview: false,
    isStale: false,
    lastSeenAt: 1,
    scanRootId: "root-content",
    scanRootName: "Root",
    scopeHealth: "healthy",
    duplicateGroupId: null,
    duplicateGroupSize: 0,
    tags: [],
    activeFindings: [],
    safeActions: [],
    revision: 7,
    contentStatus: "ready",
    contentPolicy: "enabled",
    contentSummary: "Old summary",
    contentKeywords: ["old"],
    contentLanguage: "en",
    contentProvenance: "local",
    contentTruncated: false,
    contentTextRetained: false,
    contentRevision: 2,
    ...overrides
  };
}

function contentRun(overrides: Record<string, unknown> = {}) {
  return {
    id: "content-run-race",
    scope: { kind: "roots", scanRootIds: ["root-content"] },
    mode: "local",
    providerMode: "none",
    status: "running",
    expectedLibraryRevision: 7,
    candidateFingerprint: "candidate",
    candidateResolver: "managed",
    byteBudget: 1024,
    charBudget: 1024,
    requestedCount: 3,
    materializedCount: 3,
    completedCount: 0,
    blockedCount: 0,
    skippedCount: 0,
    failedCount: 0,
    providerRevision: 0,
    providerConfirmed: false,
    cancelRequested: false,
    revision: 1,
    lastErrorCode: null,
    lastErrorDetail: null,
    createdAt: 1,
    updatedAt: 1,
    completedAt: null,
    ...overrides
  } as any;
}

function contentRunItem(runId: string, fileId: string, ordinal = 0) {
  return {
    id: `${runId}-item-${ordinal}`,
    runId,
    fileId,
    ordinal,
    status: "pending",
    rootId: "root-content",
    sourceIsDir: false,
    sourceSize: 100,
    sourceMtime: 1,
    sourceHash: "hash",
    extractorFamily: "plain_text",
    extractorVersion: "1",
    artifactId: null,
    providerStatus: "not_requested",
    providerRevision: 0,
    providerCompletedAt: null,
    errorCode: null,
    errorDetail: null
  } as any;
}

function contentRunItemsPage(runId: string, items: unknown[], nextCursor: number | null = null, hasMore = false) {
  return { runId, items, nextCursor, hasMore } as any;
}

function contentPreview(overrides: Partial<ContentPreview> = {}): ContentPreview {
  return {
    version: 1,
    requestId: "content-preview",
    scopeHealth: { scope: { kind: "roots", scanRootIds: ["root-content"] }, health: { state: "healthy", roots: [], invalidReferences: [], message: null }, rootIds: ["root-content"], policyRevisions: [] },
    exactCount: 1,
    deferredCount: 0,
    exactState: "exact",
    candidateResolver: "managed",
    candidateFingerprint: "candidate",
    perFileByteBudget: 1024,
    perFileCharBudget: 1024,
    totalByteBudget: 1024,
    totalCharBudget: 1024,
    byteBudget: 1024,
    charBudget: 1024,
    supportedCount: 1,
    unsupportedCount: 0,
    blockedCount: 0,
    failedCount: 0,
    supportedFormats: ["txt"],
    unsupportedFormats: [],
    blockedReasons: [],
    localAllowed: true,
    cloudAllowed: false,
    rawRetentionDisclosure: "none",
    sample: [],
    libraryRevision: 7,
    policyFingerprint: "policy",
    previewFingerprint: "preview",
    requiresConfirmation: true,
    ...overrides
  };
}

function ollamaReadiness(providerMode: AIProviderMode): AIProductFeatureReadiness {
  const provider: AIProductFeatureReadiness["provider"] = {
    state: "ready", reason: "provider_configuration_ready", providerMode, providerKind: "ollama",
    providerPreset: "ollama", model: "llama3.2", credentialRequired: false, credentialConfigured: false,
    settingsRevision: "r1", bindingFingerprint: "binding"
  };
  return {
    provider, managedScopes: [],
    cleanup: {
      provider, state: "disabled", reason: "cleanup_ai_disabled", cleanupAiEnabled: false,
      localAiAllowed: false, cloudAiAllowed: false, bindingFingerprint: "cleanup",
      disclosure: {
        providerPayloadIncludesFileName: true, providerPayloadIncludesParentPath: false,
        providerPayloadIncludesFullPath: false, providerPayloadIncludesFileContent: false,
        providerContentIsBounded: false
      }
    }
  };
}

async function flush(count = 3) {
  for (let index = 0; index < count; index += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  }
}

async function flushMicrotasks(count = 8) {
  for (let index = 0; index < count; index += 1) {
    await act(async () => { await Promise.resolve(); });
  }
}

function findButton(text: string): HTMLButtonElement {
  const button = [...document.body.querySelectorAll<HTMLButtonElement>("button")].find((item) => item.textContent?.includes(text));
  if (!button) throw new Error(`button not found: ${text}`);
  return button;
}

function Harness() {
  const [current, setCurrent] = useState(() => detail());
  const refresh = async () => {
    const refreshed = await tauriApi.getFileLibraryDetail(current.id);
    const refreshedPolicy = refreshed.scanRootId
      ? await tauriApi.getContentScopePolicy(refreshed.scanRootId)
      : null;
    setCurrent(refreshed);
    return { status: "applied" as const, detail: refreshed, policy: refreshedPolicy };
  };
  return <ContentUnderstandingSheet open detail={current} t={t} onClose={() => undefined} onRefreshAuthoritativeContentState={refresh} />;
}

describe("Content Understanding independent review behavior", () => {
  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    document.body.innerHTML = '<div id="test-root"></div>';
    container = document.getElementById("test-root") as HTMLDivElement;
    root = createRoot(container);
    vi.spyOn(tauriApi, "getContentScopePolicy").mockResolvedValue(policy);
    vi.spyOn(tauriApi, "listContentRuns").mockResolvedValue([]);
    vi.spyOn(tauriApi, "getActiveContentRunForFile").mockResolvedValue(null);
  });

  afterEach(() => {
    act(() => root.unmount());
    vi.unstubAllGlobals();
    resetModalInfrastructureForTests();
    vi.restoreAllMocks();
    vi.useRealTimers();
    document.body.innerHTML = "";
  });

  it("rehydrates the backend-selected active run after closing and reopening the sheet", async () => {
    const run = contentRun({ id: "content-run-reopen", completedCount: 1, updatedAt: 2 });
    const item = contentRunItem(run.id, "file-content");
    const listRuns = vi.spyOn(tauriApi, "listContentRuns").mockResolvedValueOnce([]).mockResolvedValue([run]);
    const activeRun = vi.mocked(tauriApi.getActiveContentRunForFile)
      .mockResolvedValueOnce(null)
      .mockResolvedValue({ run, items: [item] });
    const getRun = vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(run);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue(contentRunItemsPage(run.id, [item]));
    function ReopenHarness() {
      const [open, setOpen] = useState(true);
      return <>
        <button type="button" onClick={() => setOpen((current) => !current)}>toggle-content-sheet</button>
        <ContentUnderstandingSheet open={open} detail={detail()} t={t} onClose={() => setOpen(false)} />
      </>;
    }

    await act(async () => root.render(createElement(ReopenHarness)));
    await flush(6);
    expect(container.textContent).not.toContain(t("contentRunProgress"));

    await act(async () => findButton("toggle-content-sheet").click());
    await flush(2);
    await act(async () => findButton("toggle-content-sheet").click());
    await flush(10);

    expect(listRuns).toHaveBeenCalledTimes(2);
    expect(activeRun).toHaveBeenNthCalledWith(1, "file-content");
    expect(activeRun).toHaveBeenNthCalledWith(2, "file-content");
    expect(container.textContent).toContain("1/3");
    expect(container.textContent).toContain(t("contentRunExtracting"));
    expect(findButton(t("contentCancelRun"))).toBeTruthy();
    expect(getRun.mock.calls.length).toBeGreaterThanOrEqual(1);
  });

  it("does not hydrate a run from another file in the same root", async () => {
    const run = contentRun({ id: "content-run-other-file", updatedAt: 4 });
    const listRuns = vi.spyOn(tauriApi, "listContentRuns").mockResolvedValue([run]);
    const activeRun = vi.mocked(tauriApi.getActiveContentRunForFile).mockResolvedValue(null);
    const getRun = vi.spyOn(tauriApi, "getContentRun");
    const queryItems = vi.spyOn(tauriApi, "queryContentRunItems");

    await act(async () => root.render(createElement(ContentUnderstandingSheet, { open: true, detail: detail({ id: "file-a", name: "a.txt" }), t, onClose: () => undefined })));
    await flush(10);

    expect(listRuns).toHaveBeenCalledWith(10);
    expect(activeRun).toHaveBeenCalledWith("file-a");
    expect(getRun).not.toHaveBeenCalled();
    expect(queryItems).not.toHaveBeenCalled();
    expect(container.textContent).not.toContain(t("contentRunProgress"));
    expect(container.textContent).not.toContain(t("contentCancelRun"));
  });

  it("does not hydrate a run that is already terminal at the authoritative lookup", async () => {
    const authoritativeRun = contentRun({ id: "content-run-terminal-after-list", status: "completed", completedCount: 3, completedAt: 3 });
    const activeRun = vi.mocked(tauriApi.getActiveContentRunForFile).mockResolvedValue({
      run: authoritativeRun,
      items: [contentRunItem(authoritativeRun.id, "file-content")]
    });
    const getRun = vi.spyOn(tauriApi, "getContentRun");
    const queryItems = vi.spyOn(tauriApi, "queryContentRunItems");
    vi.spyOn(tauriApi, "listContentRuns").mockResolvedValue([authoritativeRun]);

    await act(async () => root.render(createElement(ContentUnderstandingSheet, { open: true, detail: detail(), t, onClose: () => undefined })));
    await flush(10);

    expect(activeRun).toHaveBeenCalledWith("file-content");
    expect(getRun).not.toHaveBeenCalled();
    expect(queryItems).not.toHaveBeenCalled();
    expect(container.textContent).not.toContain(t("contentRunProgress"));
    expect(container.textContent).toContain(t("contentRecentRuns"));
  });

  it("ignores hydration that belongs to file A after switching to file B", async () => {
    const runA = contentRun({ id: "content-run-a", updatedAt: 2 });
    let resolveA: (value: any) => void = () => undefined;
    const pendingA = new Promise<any>((resolve) => { resolveA = resolve; });
    const activeRun = vi.spyOn(tauriApi, "getActiveContentRunForFile").mockImplementation((fileId) => fileId === "file-a" ? pendingA : Promise.resolve(null));
    const getRun = vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(runA);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue(contentRunItemsPage(runA.id, [contentRunItem(runA.id, "file-a")]));
    function SwitchHarness() {
      const [current, setCurrent] = useState(() => detail({ id: "file-a", name: "a.txt" }));
      return <>
        <button type="button" onClick={() => setCurrent(detail({ id: "file-b", name: "b.txt" }))}>switch-to-b</button>
        <ContentUnderstandingSheet open detail={current} t={t} onClose={() => undefined} />
      </>;
    }

    await act(async () => root.render(createElement(SwitchHarness)));
    await act(async () => findButton("switch-to-b").click());
    await flush(6);
    resolveA({ run: runA, items: [contentRunItem(runA.id, "file-a")] });
    await flush(10);

    expect(activeRun).toHaveBeenCalledWith("file-a");
    expect(activeRun).toHaveBeenCalledWith("file-b");
    expect(getRun).not.toHaveBeenCalled();
    expect(container.textContent).not.toContain(t("contentRunProgress"));
  });

  it("keeps the newest A hydration when the sequence is A to B to A", async () => {
    const runA1 = contentRun({ id: "content-run-a1", completedCount: 1, updatedAt: 2 });
    const runA2 = contentRun({ id: "content-run-a2", completedCount: 2, updatedAt: 3 });
    let resolveA1: (value: any) => void = () => undefined;
    let resolveA2: (value: any) => void = () => undefined;
    const pendingA1 = new Promise<any>((resolve) => { resolveA1 = resolve; });
    const pendingA2 = new Promise<any>((resolve) => { resolveA2 = resolve; });
    let aCalls = 0;
    const activeRun = vi.spyOn(tauriApi, "getActiveContentRunForFile").mockImplementation((fileId) => {
      if (fileId !== "file-a") return Promise.resolve(null);
      aCalls += 1;
      return aCalls === 1 ? pendingA1 : pendingA2;
    });
    vi.spyOn(tauriApi, "getContentRun").mockImplementation(async (runId) => runId === runA1.id ? runA1 : runA2);
    vi.spyOn(tauriApi, "queryContentRunItems").mockImplementation(async (runId) => contentRunItemsPage(runId, [contentRunItem(runId, "file-a")]));
    function SwitchBackHarness() {
      const [current, setCurrent] = useState(() => detail({ id: "file-a", name: "a.txt" }));
      return <>
        <button type="button" onClick={() => setCurrent(detail({ id: "file-b", name: "b.txt" }))}>switch-a-to-b</button>
        <button type="button" onClick={() => setCurrent(detail({ id: "file-a", name: "a.txt" }))}>switch-b-to-a</button>
        <ContentUnderstandingSheet open detail={current} t={t} onClose={() => undefined} />
      </>;
    }

    await act(async () => root.render(createElement(SwitchBackHarness)));
    await act(async () => findButton("switch-a-to-b").click());
    await flush(4);
    await act(async () => findButton("switch-b-to-a").click());
    await flush(4);
    resolveA2({ run: runA2, items: [contentRunItem(runA2.id, "file-a")] });
    await flush(10);
    resolveA1({ run: runA1, items: [contentRunItem(runA1.id, "file-a")] });
    await flush(10);

    expect(activeRun).toHaveBeenCalledTimes(3);
    expect(container.textContent).toContain("2/3");
    expect(container.textContent).not.toContain("1/3");
  });

  it("uses the backend-selected newest active run without renderer-side candidate sorting", async () => {
    const older = contentRun({ id: "content-run-older", completedCount: 1, updatedAt: 2 });
    const newer = contentRun({ id: "content-run-newer", completedCount: 2, updatedAt: 3 });
    const activeRun = vi.mocked(tauriApi.getActiveContentRunForFile).mockResolvedValue({
      run: newer,
      items: [contentRunItem(newer.id, "file-content")]
    });
    const getRun = vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(newer);
    const queryItems = vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue(contentRunItemsPage(newer.id, [contentRunItem(newer.id, "file-content")]));
    vi.spyOn(tauriApi, "listContentRuns").mockResolvedValue([older, newer]);

    await act(async () => root.render(createElement(ContentUnderstandingSheet, { open: true, detail: detail(), t, onClose: () => undefined })));
    await flush(10);

    expect(activeRun).toHaveBeenCalledOnce();
    expect(activeRun).toHaveBeenCalledWith("file-content");
    expect(getRun).toHaveBeenCalledWith(newer.id);
    expect(queryItems).toHaveBeenCalledWith(newer.id, 100);
    const runSection = container.querySelector<HTMLElement>('[aria-labelledby="content-run-title"]');
    expect(runSection?.textContent).toContain("2/3");
    expect(runSection?.textContent).not.toContain("1/3");
  });

  it("fails closed when the authoritative active-run lookup fails", async () => {
    vi.mocked(tauriApi.getActiveContentRunForFile).mockRejectedValue(new Error("active_lookup_failed"));
    const getRun = vi.spyOn(tauriApi, "getContentRun");
    const queryItems = vi.spyOn(tauriApi, "queryContentRunItems");

    await act(async () => root.render(createElement(ContentUnderstandingSheet, { open: true, detail: detail(), t, onClose: () => undefined })));
    await flush(10);

    expect(getRun).not.toHaveBeenCalled();
    expect(queryItems).not.toHaveBeenCalled();
    expect(container.textContent).not.toContain(t("contentRunProgress"));
    expect(container.textContent).not.toContain(t("contentCancelRun"));
  });

  it("keeps recent terminal history without hydrating an active run", async () => {
    const runs = [
      contentRun({ id: "content-run-completed", status: "completed", completedAt: 2 }),
      contentRun({ id: "content-run-failed", status: "failed", updatedAt: 1 })
    ];
    const getRun = vi.spyOn(tauriApi, "getContentRun");
    const queryItems = vi.spyOn(tauriApi, "queryContentRunItems");
    vi.spyOn(tauriApi, "listContentRuns").mockResolvedValue(runs);

    await act(async () => root.render(createElement(ContentUnderstandingSheet, { open: true, detail: detail(), t, onClose: () => undefined })));
    await flush(10);

    expect(getRun).not.toHaveBeenCalled();
    expect(queryItems).not.toHaveBeenCalled();
    expect(container.textContent).not.toContain(t("contentRunProgress"));
    expect(container.textContent).toContain(t("contentRecentRuns"));
  });

  it("refreshes the open sheet after rebuild and uses the refreshed revision for delete", async () => {
    const rebuilt = detail({ revision: 8, contentRevision: 3, contentSummary: "New summary", contentKeywords: ["new"] });
    const purged = detail({ revision: 9, contentRevision: null, contentSummary: null, contentKeywords: [] });
    const getDetail = vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValueOnce(rebuilt).mockResolvedValueOnce(purged);
    const rebuild = vi.spyOn(tauriApi, "rebuildContentArtifact").mockResolvedValue({} as never);
    const remove = vi.spyOn(tauriApi, "deleteContentArtifact").mockResolvedValue(true);

    await act(async () => root.render(createElement(Harness)));
    await flush();
    expect(container.textContent).toContain("Old summary");

    await act(async () => findButton("重建内容").click());
    const confirmRebuild = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => confirmRebuild?.click());
    await flush();
    expect(rebuild).toHaveBeenCalledWith("file-content", 2, true);
    expect(container.textContent).toContain("New summary");
    expect(container.textContent).toContain("new");

    await act(async () => findButton("删除内容数据").click());
    const confirmDelete = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => confirmDelete?.click());
    await flush();
    expect(remove).toHaveBeenCalledWith("file-content", 3, true);
    expect(getDetail).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("当前文件还没有内容产物");
  });

  it("refreshes the detail and explains a revision conflict", async () => {
    const refreshed = detail({ revision: 9, contentRevision: 4, contentSummary: "Concurrent summary", contentKeywords: ["concurrent"] });
    const getDetail = vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(refreshed);
    const rebuild = vi.spyOn(tauriApi, "rebuildContentArtifact").mockRejectedValue(new Error("content_revision_conflict"));

    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton("重建内容").click());
    const confirmRebuild = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => confirmRebuild?.click());
    await flush();

    expect(rebuild).toHaveBeenCalledWith("file-content", 2, true);
    expect(getDetail).toHaveBeenCalledWith("file-content");
    expect(container.textContent).toContain("内容或策略状态已变化，请基于最新状态重新确认。");
    expect(container.textContent).toContain("Concurrent summary");
  });

  it("requires separate local grants for logs and code and excludes provider use", async () => {
    vi.spyOn(tauriApi, "getContentScopePolicy").mockResolvedValue(policy);
    await act(async () => root.render(createElement(Harness)));
    await flush();
    const check = (text: string) => [...container.querySelectorAll("label")]
      .find(label => label.textContent?.includes(text))!.querySelector("input")!;
    expect(check("日志文件").checked).toBe(false);
    await act(async () => check("源码（").click());
    expect(check("日志文件").checked).toBe(false);
    expect(check("允许云端理解").disabled).toBe(true);
    await act(async () => check("源码（").click());
    await act(async () => check("允许云端理解").click());
    expect(check("日志文件").disabled).toBe(true);
    expect(check("源码（").disabled).toBe(true);
  });

  it.each(["local", "cloud"] as const)("confirms only the disclosed %s Ollama destination", async (destination) => {
    const cloudAllowed = destination === "cloud";
    vi.mocked(tauriApi.getContentScopePolicy).mockResolvedValue({ ...policy, extractorFamilies: ["txt"], cloudAllowed });
    vi.spyOn(tauriApi, "getAIFeatureReadiness").mockResolvedValue(ollamaReadiness(destination));
    const preview = vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview({
      providerDestination: destination, cloudAllowed
    }));
    const start = vi.spyOn(tauriApi, "startContentRun").mockRejectedValue(new Error("content_preview_confirmation_or_revision_required"));
    const save = vi.spyOn(tauriApi, "setContentScopePolicy");
    await act(async () => root.render(createElement(Harness)));
    await flush();
    const button = findButton(t("contentProviderUnderstanding"));
    expect(button.disabled).toBe(false);
    await act(async () => button.click());
    expect(preview).toHaveBeenCalledWith(expect.objectContaining({
      mode: "understand", providerMode: "existing_interactive_provider", selectionFileIds: ["file-content"]
    }));
    expect(start).not.toHaveBeenCalled();
    expect(document.getElementById("content-review-title")?.textContent).toContain(cloudAllowed ? "云端" : "本地模型");
    expect(document.body.textContent).toContain(t(cloudAllowed ? "contentProviderDisclosure" : "contentModelDisclosure"));
    await act(async () => findButton(t("contentConfirmStart")).click());
    expect(start).toHaveBeenCalledExactlyOnceWith({ ...preview.mock.calls[0][0], previewFingerprint: "preview", confirmed: true });
    expect(save).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain(t("contentRevisionChanged"));
    expect(document.getElementById("content-review-title")).toBeNull();
  });

  it("keeps external Ollama blocked when only local processing is authorized", async () => {
    vi.mocked(tauriApi.getContentScopePolicy).mockResolvedValue({ ...policy, extractorFamilies: ["txt"] });
    vi.spyOn(tauriApi, "getAIFeatureReadiness").mockResolvedValue(ollamaReadiness("cloud"));
    const preview = vi.spyOn(tauriApi, "previewContent");
    await act(async () => root.render(createElement(Harness)));
    await flush();
    expect(findButton(t("contentPreviewLocal")).disabled).toBe(false);
    expect(findButton(t("contentProviderUnderstanding")).disabled).toBe(true);
    expect(preview).not.toHaveBeenCalled();
  });

  it.each(["disabled", "unavailable"])("keeps local extraction available while provider readiness is %s", async state => {
    vi.mocked(tauriApi.getContentScopePolicy).mockResolvedValue({ ...policy, extractorFamilies: ["txt"], cloudAllowed: true });
    const readiness = vi.spyOn(tauriApi, "getAIFeatureReadiness");
    const disabled = ollamaReadiness("local");
    disabled.provider.state = "disabled";
    if (state === "disabled") readiness.mockResolvedValue(disabled);
    else readiness.mockRejectedValue(new Error("provider_settings_unavailable"));
    await act(async () => root.render(createElement(Harness)));
    await flush();
    expect(findButton(t("contentPreviewLocal")).disabled).toBe(false);
    expect(findButton(t("contentProviderUnderstanding")).disabled).toBe(true);
  });

  it("requires the preview itself to permit a remote Ollama destination", async () => {
    vi.mocked(tauriApi.getContentScopePolicy).mockResolvedValue({ ...policy, extractorFamilies: ["txt"], cloudAllowed: true });
    vi.spyOn(tauriApi, "getAIFeatureReadiness").mockResolvedValue(ollamaReadiness("cloud"));
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview({ providerDestination: "cloud", cloudAllowed: false }));
    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton(t("contentProviderUnderstanding")).click());
    expect(document.getElementById("content-review-title")).toBeNull();
    expect(document.body.textContent).toContain(t("contentProviderChanged"));
  });

  it.each([undefined, null, "cloud"] as const)("rejects a missing or conflicting server destination (%s)", async (providerDestination) => {
    vi.mocked(tauriApi.getContentScopePolicy).mockResolvedValue({ ...policy, extractorFamilies: ["txt"], cloudAllowed: true });
    vi.spyOn(tauriApi, "getAIFeatureReadiness").mockResolvedValue(ollamaReadiness("local"));
    const preview = vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview({ providerDestination, cloudAllowed: true }));
    const start = vi.spyOn(tauriApi, "startContentRun");
    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton(t("contentProviderUnderstanding")).click());
    expect(preview).toHaveBeenCalledOnce();
    expect(document.getElementById("content-review-title")).toBeNull();
    expect(document.body.textContent).toContain(t("contentProviderChanged"));
    expect(start).not.toHaveBeenCalled();
  });

  it("drops a delayed provider preview after switching to another file", async () => {
    vi.mocked(tauriApi.getContentScopePolicy).mockResolvedValue({ ...policy, extractorFamilies: ["txt"], cloudAllowed: true });
    vi.spyOn(tauriApi, "getAIFeatureReadiness").mockResolvedValue(ollamaReadiness("cloud"));
    let resolve!: (preview: ContentPreview) => void;
    const preview = vi.spyOn(tauriApi, "previewContent").mockImplementation(() => new Promise<ContentPreview>(done => { resolve = done; }));
    const render = (id: string) => act(async () => root.render(
      <ContentUnderstandingSheet open detail={detail({ id })} t={t} onClose={() => undefined} />
    ));
    await render("first");
    await flush();
    await act(async () => findButton(t("contentProviderUnderstanding")).click());
    expect(preview).toHaveBeenCalledOnce();
    await render("second");
    await flush();
    await act(async () => resolve(contentPreview({ providerDestination: "cloud", cloudAllowed: true })));
    expect(document.getElementById("content-review-title")).toBeNull();
    expect(findButton(t("contentPreviewLocal")).disabled).toBe(false);
  });

  it("refreshes policy after a save conflict and uses the new revision on a manual retry", async () => {
    const refreshed = detail({ revision: 9, contentRevision: 4, contentSummary: "Concurrent policy summary" });
    const latestPolicy = { ...policy, rootRevision: 5, policyRevision: 3, enabled: false };
    const getDetail = vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(refreshed);
    const getPolicy = vi.spyOn(tauriApi, "getContentScopePolicy")
      .mockResolvedValueOnce(policy)
      .mockResolvedValueOnce(latestPolicy)
      .mockResolvedValue(latestPolicy);
    const save = vi.spyOn(tauriApi, "setContentScopePolicy")
      .mockRejectedValueOnce(new Error("content_policy_revision_conflict"))
      .mockResolvedValue(latestPolicy);

    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton("保存根目录策略").click());
    const firstConfirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => firstConfirm?.click());
    await flush();

    expect(save).toHaveBeenNthCalledWith(1, expect.objectContaining({ expectedRootRevision: 4, expectedPolicyRevision: 2 }));
    expect(getDetail).toHaveBeenCalledWith("file-content");
    expect(getPolicy).toHaveBeenCalledWith("root-content");
    expect(container.textContent).toContain("内容或策略状态已变化，请基于最新状态重新确认。");

    await act(async () => findButton("保存根目录策略").click());
    const secondConfirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => secondConfirm?.click());
    await flush();
    expect(save).toHaveBeenNthCalledWith(2, expect.objectContaining({ expectedRootRevision: 5, expectedPolicyRevision: 3 }));
    expect(getDetail).toHaveBeenCalledTimes(2);
  });

  it("refreshes policy after purge conflict without automatically retrying", async () => {
    const refreshed = detail({ revision: 10, contentRevision: 4, contentSummary: "Purge changed" });
    const latestPolicy = { ...policy, rootRevision: 6, policyRevision: 4 };
    vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(refreshed);
    vi.spyOn(tauriApi, "getContentScopePolicy")
      .mockResolvedValueOnce(policy)
      .mockResolvedValueOnce(latestPolicy)
      .mockResolvedValue(latestPolicy);
    const purge = vi.spyOn(tauriApi, "purgeContentScope")
      .mockRejectedValueOnce(new Error("content_policy_revision_conflict"))
      .mockResolvedValue(0);

    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton("清空此根目录内容").click());
    const firstConfirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => firstConfirm?.click());
    await flush();
    expect(purge).toHaveBeenCalledOnce();
    expect(purge.mock.calls[0]?.[0]?.expectedPolicyRevisions[0]).toMatchObject({ rootRevision: 4, policyRevision: 2 });
    expect(container.textContent).toContain("内容或策略状态已变化，请基于最新状态重新确认。");

    await act(async () => findButton("清空此根目录内容").click());
    const secondConfirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => secondConfirm?.click());
    await flush();
    expect(purge).toHaveBeenCalledTimes(2);
    expect(purge.mock.calls[1]?.[0]?.expectedPolicyRevisions[0]).toMatchObject({ rootRevision: 6, policyRevision: 4 });
  });

  it("keeps the conflict error and does not retry when authoritative refresh fails", async () => {
    const getDetail = vi.spyOn(tauriApi, "getFileLibraryDetail").mockRejectedValue(new Error("detail_refresh_failed"));
    const save = vi.spyOn(tauriApi, "setContentScopePolicy").mockRejectedValue(new Error("content_policy_revision_conflict"));

    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton("保存根目录策略").click());
    const confirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => confirm?.click());
    await flush();

    expect(save).toHaveBeenCalledOnce();
    expect(getDetail).toHaveBeenCalledWith("file-content");
    expect(container.textContent).toContain("内容任务未能完成");
  });

  it("refreshes the detail once when a content run reaches a terminal state", async () => {
    const run = {
      id: "content-run-terminal",
      scope: { kind: "roots", scanRootIds: ["root-content"] },
      mode: "local",
      providerMode: "none",
      status: "completed",
      expectedLibraryRevision: 7,
      candidateFingerprint: "candidate",
      candidateResolver: "managed",
      byteBudget: 1024,
      charBudget: 1024,
      requestedCount: 1,
      materializedCount: 1,
      completedCount: 1,
      blockedCount: 0,
      skippedCount: 0,
      failedCount: 0,
      providerRevision: 0,
      providerConfirmed: false,
      cancelRequested: false,
      revision: 1,
      lastErrorCode: null,
      lastErrorDetail: null,
      createdAt: 1,
      updatedAt: 2,
      completedAt: 2
    };
    const refreshed = detail({ revision: 8, contentRevision: 3, contentSummary: "Terminal summary", contentKeywords: ["terminal"] });
    const getDetail = vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(refreshed);
    const refreshedPolicy = { ...policy, rootRevision: 5, policyRevision: 3, enabled: false };
    vi.spyOn(tauriApi, "getContentScopePolicy").mockResolvedValueOnce(policy).mockResolvedValue(refreshedPolicy);
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue({
      version: 1,
      requestId: "content-preview",
      scopeHealth: { scope: { kind: "roots", scanRootIds: ["root-content"] }, health: { state: "healthy", roots: [], invalidReferences: [], message: null }, rootIds: ["root-content"], policyRevisions: [] },
      exactCount: 1,
      deferredCount: 0,
      exactState: "exact",
      candidateResolver: "managed",
      candidateFingerprint: "candidate",
      perFileByteBudget: 1024,
      perFileCharBudget: 1024,
      totalByteBudget: 1024,
      totalCharBudget: 1024,
      byteBudget: 1024,
      charBudget: 1024,
      supportedCount: 1,
      unsupportedCount: 0,
      blockedCount: 0,
      failedCount: 0,
      supportedFormats: ["txt"],
      unsupportedFormats: [],
      blockedReasons: [],
      localAllowed: true,
      cloudAllowed: false,
      rawRetentionDisclosure: "none",
      sample: [],
      libraryRevision: 7,
      policyFingerprint: "policy",
      previewFingerprint: "preview",
      requiresConfirmation: true
    } as never);
    const start = vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(run as never);
    const getRun = vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(run as never);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue({ items: [], nextCursor: null, hasMore: false } as never);

    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton("预览本地提取").click());
    await flush();
    await act(async () => findButton("确认并启动").click());
    await flush(6);

    expect(start).toHaveBeenCalledOnce();
    expect(getDetail).toHaveBeenCalledOnce();
    expect(container.textContent).toContain("Terminal summary");
    expect(container.querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(false);
    expect(container.textContent).not.toContain(t("contentSavePolicyFirst"));

    const terminalPollCalls = getRun.mock.calls.length;
    vi.useFakeTimers();
    await act(async () => { await vi.advanceTimersByTimeAsync(8_000); });
    expect(getRun.mock.calls.length).toBe(terminalPollCalls);
    expect(getDetail).toHaveBeenCalledOnce();
  });

  it("treats a partially completed content run as terminal", async () => {
    const run = contentRun({
      id: "content-run-partial",
      status: "partially_completed",
      requestedCount: 2,
      materializedCount: 2,
      completedCount: 1,
      blockedCount: 1,
      failedCount: 0,
      completedAt: 2
    });
    const refreshed = detail({ revision: 8, contentRevision: 3, contentSummary: "Partial summary", contentKeywords: ["partial"] });
    const getDetail = vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(refreshed);
    const refreshedPolicy = { ...policy, rootRevision: 5, policyRevision: 3, enabled: false };
    vi.spyOn(tauriApi, "getContentScopePolicy").mockResolvedValueOnce(policy).mockResolvedValue(refreshedPolicy);
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview());
    const start = vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(run as never);
    const getRun = vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(run as never);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue({ runId: run.id, items: [], nextCursor: null, hasMore: false });

    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton("预览本地提取").click());
    await flush();
    await act(async () => findButton("确认并启动").click());
    await flush(6);

    expect(start).toHaveBeenCalledOnce();
    expect(getDetail).toHaveBeenCalledOnce();
    expect(container.textContent).toContain("部分完成");
    expect(container.textContent).toContain("Partial summary");
    expect([...container.querySelectorAll<HTMLButtonElement>("button")].some((button) => button.textContent?.includes(t("contentCancelRun")))).toBe(false);

    const terminalPollCalls = getRun.mock.calls.length;
    vi.useFakeTimers();
    await act(async () => { await vi.advanceTimersByTimeAsync(8_000); });
    expect(getRun.mock.calls.length).toBe(terminalPollCalls);
  });

  it("renders FTS markers as text and revalidates the managed hit before preview", async () => {
    const file = detail();
    const onPreview = vi.fn();
    vi.spyOn(tauriApi, "getContentCatalogRevision").mockResolvedValue(3);
    vi.spyOn(tauriApi, "queryContentArtifacts").mockResolvedValue({
      artifacts: [{ id: "artifact", fileId: file.id, revision: 2, fileName: "memo.txt", matchExcerpt: "<img> \uE000memo\uE001" } as never],
      nextCursor: null, hasMore: false, libraryRevision: 7, contentRevision: 3
    });
    vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValueOnce(file).mockResolvedValueOnce({ ...file, isStale: true });
    await act(async () => root.render(<ContentSearchPanel scope={{ kind: "all_enabled_roots" }} expectedLibraryRevision={7} t={t} onPreview={onPreview} />));
    const input = container.querySelector("input")!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, "memo");
    await act(async () => { input.dispatchEvent(new InputEvent("input", { bubbles: true })); });
    await act(async () => findButton(t("contentSearchAction")).click());
    await flush();
    expect(container.querySelector("mark")?.textContent).toBe("memo");
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("<img>");
    await act(async () => { window.dispatchEvent(new Event("blur")); });
    expect(container.textContent).not.toContain("memo.txt");
    expect(container.querySelector("mark")).toBeNull();
    await act(async () => findButton(t("contentSearchAction")).click());
    await flush();
    await act(async () => findButton(t("openPreview")).click());
    expect(onPreview).toHaveBeenCalledWith(file);
    await act(async () => findButton(t("openPreview")).click());
    expect(onPreview).toHaveBeenCalledTimes(1);
    expect(container.textContent).toContain(t("contentSearchRemount"));
  });

  it("continues incomplete verification without treating a timeout as an empty result", async () => {
    vi.spyOn(tauriApi, "getContentCatalogRevision").mockResolvedValue(3);
    const query = vi.spyOn(tauriApi, "queryContentArtifacts")
      .mockResolvedValueOnce({ artifacts: [], verificationPending: true, nextCursor: "opaque", hasMore: true, libraryRevision: 7, contentRevision: 3 })
      .mockRejectedValueOnce(new Error("content_query_timeout"))
      .mockRejectedValueOnce(new Error("content_scope_unavailable"))
      .mockRejectedValueOnce(new Error("content_query_cancelled"))
      .mockResolvedValueOnce({ artifacts: [], nextCursor: null, hasMore: false, libraryRevision: 7, contentRevision: 3 });
    await act(async () => root.render(<ContentSearchPanel scope={{ kind: "all_enabled_roots" }} expectedLibraryRevision={7} t={t} />));
    const input = container.querySelector("input")!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, "memo");
    await act(async () => { input.dispatchEvent(new InputEvent("input", { bubbles: true })); });
    for (const status of ["contentSearchPartial","contentSearchTimeout","contentSearchAccess","contentSearchCancelled","contentSearchEmpty"] as const) {
      await act(async () => findButton(t(status === "contentSearchTimeout" ? "contentSearchContinue" : "contentSearchAction")).click());
      await flush();
      expect(container.querySelector('[role="status"]')?.textContent).toBe(t(status));
    }
    expect(query.mock.calls[1][0]).toMatchObject({ cursor: "opaque", expectedContentRevision: 3 });
  });

  it("does not publish a stale content search after the query changes", async () => {
    let resolveAlpha: (page: any) => void = () => undefined;
    const cancel = vi.spyOn(tauriApi, "cancelContentQuery").mockResolvedValue(undefined);
    const alphaPage = new Promise((resolve) => { resolveAlpha = resolve; });
    const getRevision = vi.spyOn(tauriApi, "getContentCatalogRevision").mockResolvedValue(1);
    const search = vi.spyOn(tauriApi, "queryContentArtifacts").mockImplementation(({ query }: { query: string }) => {
      if (query === "alpha") return alphaPage as any;
      return Promise.resolve({ artifacts: [{ id: "artifact-beta", summary: "Beta result" }], nextCursor: null, hasMore: false, libraryRevision: 7, contentRevision: 1 });
    });

    await act(async () => root.render(createElement(Harness)));
    await flush();
    const input = container.querySelector<HTMLInputElement>(`input[placeholder="${t("contentSearchPlaceholder")}"]`);
    expect(input).not.toBeNull();
    const setInputValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    setInputValue?.call(input, "alpha");
    await act(async () => input?.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: "alpha" })));
    await act(async () => findButton(t("contentSearchAction")).click());
    await vi.waitFor(() => expect(search).toHaveBeenCalledWith(expect.objectContaining({ query: "alpha" })));

    setInputValue?.call(input, "beta");
    await act(async () => input?.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: "beta" })));
    await act(async () => findButton(t("contentSearchAction")).click());
    await flush(6);

    expect(cancel).toHaveBeenCalledWith(search.mock.calls[0][0].queryId);
    expect(getRevision).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("Beta result");
    resolveAlpha({ artifacts: [{ id: "artifact-alpha", summary: "Alpha result" }], nextCursor: null, hasMore: false, libraryRevision: 7, contentRevision: 1 });
    await flush(6);
    expect(container.textContent).not.toContain("Alpha result");
    expect(container.textContent).toContain("Beta result");
  });

  it("preserves an unsaved policy draft while a terminal run refresh is pending", async () => {
    const run = contentRun({ id: "content-run-dirty-refresh", status: "completed", revision: 2, completedCount: 1, completedAt: 2 });
    const refreshed = detail({ revision: 8, contentRevision: 3, contentSummary: "Terminal policy refresh" });
    const refreshedPolicy = { ...policy, rootRevision: 5, policyRevision: 3, enabled: true };
    const savedPolicy = { ...refreshedPolicy, enabled: false, policyRevision: 4 };
    let resolveRefresh: (result: ContentRefreshResult) => void = () => undefined;
    const refresh = vi.fn()
      .mockImplementationOnce(() => new Promise<ContentRefreshResult>((resolve) => { resolveRefresh = resolve; }))
      .mockResolvedValue({ status: "applied", detail: refreshed, policy: savedPolicy });
    const save = vi.spyOn(tauriApi, "setContentScopePolicy").mockResolvedValue(savedPolicy);
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview());
    vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(run as never);
    vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(run as never);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue({ runId: run.id, items: [], nextCursor: null, hasMore: false });
    function DirtyRefreshHarness() {
      const [current, setCurrent] = useState(() => detail());
      const refreshAuthoritative = async () => {
        const outcome = await refresh();
        if (outcome.status === "applied") setCurrent(outcome.detail);
        return outcome;
      };
      return <ContentUnderstandingSheet open detail={current} t={t} onClose={() => undefined} onRefreshAuthoritativeContentState={refreshAuthoritative} />;
    }

    await act(async () => root.render(createElement(DirtyRefreshHarness)));
    await flush();
    await act(async () => findButton("预览本地提取").click());
    await flush();
    await act(async () => findButton("确认并启动").click());
    await vi.waitFor(() => expect(refresh).toHaveBeenCalledOnce());

    const enabled = container.querySelector<HTMLInputElement>('input[type="checkbox"]');
    expect(enabled).toBeTruthy();
    await act(async () => enabled?.click());
    expect(enabled?.checked).toBe(false);
    expect(container.textContent).toContain(t("contentSavePolicyFirst"));

    resolveRefresh({ status: "applied", detail: refreshed, policy: refreshedPolicy });
    await flush(8);

    expect(container.querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(false);
    expect(container.textContent).toContain(t("contentSavePolicyFirst"));
    expect(container.textContent).toContain("Terminal policy refresh");

    await act(async () => findButton("保存根目录策略").click());
    const confirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => confirm?.click());
    await flush(8);
    expect(save).toHaveBeenCalledWith(expect.objectContaining({
      expectedRootRevision: 5,
      expectedPolicyRevision: 3,
      policy: expect.objectContaining({ enabled: false })
    }));
    expect(container.textContent).toContain(t("contentPolicySaved"));
    expect(container.textContent).not.toContain(t("contentSavePolicyFirst"));
  });

  it("keeps a local policy draft after an authoritative revision conflict", async () => {
    const refreshed = detail({ revision: 9, contentRevision: 4, contentSummary: "Concurrent policy summary" });
    const latestPolicy = { ...policy, rootRevision: 5, policyRevision: 3, enabled: true };
    vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(refreshed);
    vi.spyOn(tauriApi, "getContentScopePolicy").mockResolvedValueOnce(policy).mockResolvedValue(latestPolicy);
    const save = vi.spyOn(tauriApi, "setContentScopePolicy").mockRejectedValue(new Error("content_policy_revision_conflict"));

    await act(async () => root.render(createElement(Harness)));
    await flush();
    const enabled = container.querySelector<HTMLInputElement>('input[type="checkbox"]');
    await act(async () => enabled?.click());
    expect(enabled?.checked).toBe(false);

    await act(async () => findButton("保存根目录策略").click());
    const confirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => confirm?.click());
    await flush(8);

    expect(save).toHaveBeenCalledWith(expect.objectContaining({ policy: expect.objectContaining({ enabled: false }) }));
    expect(container.querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(false);
    expect(container.textContent).toContain(t("contentRevisionChanged"));
    expect(container.textContent).toContain(t("contentSavePolicyFirst"));
  });

  it("keeps a local restriction without restoring unedited grants revoked on another revision", async () => {
    const original = { ...policy, cloudAllowed: true, rawRetentionMode: "bounded" as const, rawRetentionChars: 400 };
    const latest = { ...policy, policyRevision: 3, localAllowed: false, maxPages: 3, extractorFamilies: ["txt"] };
    vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(detail());
    vi.spyOn(tauriApi, "getContentScopePolicy").mockResolvedValueOnce(original).mockResolvedValue(latest);
    const save = vi.spyOn(tauriApi, "setContentScopePolicy").mockRejectedValue(new Error("content_policy_revision_conflict"));
    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => container.querySelector<HTMLInputElement>('input[type="checkbox"]')?.click());
    for (let attempt = 0; attempt < 2; attempt++) {
      await act(async () => findButton("保存根目录策略").click());
      const confirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
      await act(async () => confirm?.click());
      await flush(8);
      expect(save).toHaveBeenCalledTimes(attempt + 1);
    }
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ policy: { ...latest, enabled: false } }));
  });

  it("merges current CAS revisions into a dirty draft across repeated conflicts and succeeds on retry", async () => {
    const refreshed = detail({ revision: 9, contentRevision: 4, contentSummary: "Retryable policy summary" });
    const latestPolicyA = { ...policy, rootRevision: 5, policyRevision: 3, enabled: true, maxBytes: 4096 };
    const latestPolicyB = { ...policy, rootRevision: 6, policyRevision: 4, enabled: true, maxBytes: 8192 };
    const savedPolicy = { ...latestPolicyB, enabled: false, maxBytes: 2048, policyRevision: 5 };
    vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(refreshed);
    vi.spyOn(tauriApi, "getContentScopePolicy")
      .mockResolvedValueOnce(policy)
      .mockResolvedValueOnce(latestPolicyA)
      .mockResolvedValueOnce(latestPolicyB)
      .mockResolvedValue(savedPolicy);
    const save = vi.spyOn(tauriApi, "setContentScopePolicy")
      .mockRejectedValueOnce(new Error("content_policy_revision_conflict"))
      .mockRejectedValueOnce(new Error("content_policy_revision_conflict"))
      .mockResolvedValue(savedPolicy);

    await act(async () => root.render(createElement(Harness)));
    await flush();
    const enabled = container.querySelector<HTMLInputElement>('input[type="checkbox"]');
    const maxBytes = container.querySelectorAll<HTMLInputElement>('input[type="number"]')[0];
    await act(async () => enabled?.click());
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
      setter?.call(maxBytes, "2048");
      maxBytes.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(enabled?.checked).toBe(false);
    expect(maxBytes.value).toBe("2048");

    for (const expected of [{ rootRevision: 4, policyRevision: 2 }, { rootRevision: 5, policyRevision: 3 }]) {
      await act(async () => findButton("保存根目录策略").click());
      const confirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
      await act(async () => confirm?.click());
      await flush(8);
      expect(save).toHaveBeenLastCalledWith(expect.objectContaining({
        expectedRootRevision: expected.rootRevision,
        expectedPolicyRevision: expected.policyRevision,
        policy: expect.objectContaining({ enabled: false, maxBytes: 2048 })
      }));
      expect(container.querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(false);
      expect(container.querySelectorAll<HTMLInputElement>('input[type="number"]')[0]?.value).toBe("2048");
    }

    await act(async () => findButton("保存根目录策略").click());
    const finalConfirm = [...document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button')].find((button) => button.textContent === "确认");
    await act(async () => finalConfirm?.click());
    await flush(8);
    expect(save).toHaveBeenLastCalledWith(expect.objectContaining({
      expectedRootRevision: 6,
      expectedPolicyRevision: 4,
      policy: expect.objectContaining({ enabled: false, maxBytes: 2048 })
    }));
    expect(container.textContent).toContain(t("contentPolicySaved"));
    expect(container.textContent).not.toContain(t("contentSavePolicyFirst"));
  });

  it("keeps the newer terminal refresh and stays silent when the older refresh is superseded", async () => {
    const run = contentRun({ id: "content-run-superseded", status: "completed", revision: 2, completedCount: 1, completedAt: 2 });
    const refreshedB = detail({ revision: 9, contentRevision: 4, contentSummary: "Refresh B" });
    const refreshedA = detail({ revision: 8, contentRevision: 3, contentSummary: "Refresh A" });
    let resolveA: (value: FileLibraryDetail) => void = () => undefined;
    let resolveB: (value: FileLibraryDetail) => void = () => undefined;
    let detailCalls = 0;
    const getDetail = vi.spyOn(tauriApi, "getFileLibraryDetail").mockImplementation(() => {
      detailCalls += 1;
      return detailCalls === 1
        ? new Promise<FileLibraryDetail>((resolve) => { resolveA = resolve; })
        : new Promise<FileLibraryDetail>((resolve) => { resolveB = resolve; });
    });
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview());
    vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(run as never);
    vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(run as never);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue({ runId: run.id, items: [], nextCursor: null, hasMore: false });
    let refreshEpoch = 0;
    function RaceHarness() {
      const [current, setCurrent] = useState(() => detail());
      const refresh = async () => {
        const ownerEpoch = ++refreshEpoch;
        const refreshed = await tauriApi.getFileLibraryDetail(current.id);
        if (ownerEpoch !== refreshEpoch) return { status: "superseded" as const };
        const refreshedPolicy = refreshed.scanRootId
          ? await tauriApi.getContentScopePolicy(refreshed.scanRootId)
          : null;
        if (ownerEpoch !== refreshEpoch) return { status: "superseded" as const };
        setCurrent(refreshed);
        return { status: "applied" as const, detail: refreshed, policy: refreshedPolicy };
      };
      return <ContentUnderstandingSheet open detail={current} t={t} onClose={() => undefined} onRefreshAuthoritativeContentState={refresh} />;
    }

    await act(async () => root.render(createElement(RaceHarness)));
    await flush();
    await act(async () => findButton("预览本地提取").click());
    await flush();
    await act(async () => findButton("确认并启动").click());
    await flush(6);
    expect(getDetail).toHaveBeenCalledOnce();

    await act(async () => findButton("刷新任务").click());
    await vi.waitFor(() => expect(getDetail).toHaveBeenCalledTimes(2));
    resolveB(refreshedB);
    await flush(8);
    expect(container.textContent).toContain("Refresh B");

    resolveA(refreshedA);
    await flush(8);
    expect(container.textContent).toContain("Refresh B");
    expect(container.textContent).not.toContain("Refresh A");
    expect(container.textContent).not.toContain("内容任务未能完成");
    expect(getDetail).toHaveBeenCalledTimes(2);
  });

  it("keeps the newest run revision when an older polling generation resolves later", async () => {
    const initialRun = contentRun({ status: "running", revision: 1 });
    const newerRun = contentRun({ status: "completed", revision: 3, completedCount: 3, updatedAt: 3, completedAt: 3 });
    const olderRun = contentRun({ status: "running", revision: 2, completedCount: 1, updatedAt: 2 });
    let resolveOlder: (value: any) => void = () => undefined;
    const firstPoll = new Promise<any>((resolve) => { resolveOlder = resolve; });
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview());
    vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(initialRun);
    const getRun = vi.spyOn(tauriApi, "getContentRun").mockReturnValueOnce(firstPoll).mockResolvedValue(newerRun);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue({ runId: initialRun.id, items: [], nextCursor: null, hasMore: false });
    vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(detail({ revision: 8, contentRevision: 3, contentSummary: "Newest" }));

    await act(async () => root.render(createElement(Harness)));
    await flush();
    await act(async () => findButton("预览本地提取").click());
    await flush();
    await act(async () => findButton("确认并启动").click());
    await flush(6);
    expect(getRun).toHaveBeenCalledOnce();

    await act(async () => findButton("刷新任务").click());
    await flush(6);
    resolveOlder(olderRun);
    await flush(6);

    expect(getRun.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(container.textContent).toContain("已完成");
    expect(container.textContent).toContain("3/3");
  });

  it("claims terminal refresh before awaiting, retries after failure, and does not refresh twice after success", async () => {
    const run = contentRun({ status: "completed", revision: 2, completedCount: 1, completedAt: 2 });
    const refreshed = detail({ revision: 8, contentRevision: 3, contentSummary: "Retried terminal" });
    vi.useFakeTimers();
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview());
    vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(run);
    vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(run);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue({ runId: run.id, items: [], nextCursor: null, hasMore: false });
    const getDetail = vi.spyOn(tauriApi, "getFileLibraryDetail").mockRejectedValueOnce(new Error("first_terminal_refresh_failed")).mockResolvedValue(refreshed);

    await act(async () => root.render(createElement(Harness)));
    await flushMicrotasks();
    await act(async () => findButton("预览本地提取").click());
    await flushMicrotasks();
    await act(async () => findButton("确认并启动").click());
    await flushMicrotasks(8);
    expect(getDetail).toHaveBeenCalledOnce();
    expect(container.textContent).toContain("内容任务未能完成");

    await act(async () => { await vi.advanceTimersByTimeAsync(2_000); });
    await flushMicrotasks(8);
    expect(getDetail).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("Retried terminal");

    await act(async () => { await vi.advanceTimersByTimeAsync(8_000); });
    await flushMicrotasks(8);
    expect(getDetail).toHaveBeenCalledTimes(2);
  });

  it("keeps polling until terminal run items and detail hydration both succeed", async () => {
    const run = contentRun({ status: "completed", revision: 2, completedCount: 1, completedAt: 2 });
    const refreshed = detail({ revision: 8, contentRevision: 3, contentSummary: "Retried item page" });
    vi.useFakeTimers();
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview());
    vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(run);
    vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(run);
    const queryItems = vi.spyOn(tauriApi, "queryContentRunItems")
      .mockRejectedValueOnce(new Error("first_terminal_items_failed"))
      .mockResolvedValue({ runId: run.id, items: [], nextCursor: null, hasMore: false });
    vi.spyOn(tauriApi, "getFileLibraryDetail").mockResolvedValue(refreshed);
    function StablePollingHarness() {
      const [current, setCurrent] = useState(() => detail());
      const refresh = useCallback(async () => {
        const next = await tauriApi.getFileLibraryDetail(current.id);
        const nextPolicy = next.scanRootId
          ? await tauriApi.getContentScopePolicy(next.scanRootId)
          : null;
        setCurrent(next);
        return { status: "applied" as const, detail: next, policy: nextPolicy };
      }, [current.id]);
      return <ContentUnderstandingSheet open detail={current} t={t} onClose={() => undefined} onRefreshAuthoritativeContentState={refresh} />;
    }

    await act(async () => root.render(createElement(StablePollingHarness)));
    await flushMicrotasks();
    await act(async () => findButton("预览本地提取").click());
    await flushMicrotasks();
    await act(async () => findButton("确认并启动").click());
    await flushMicrotasks(8);

    expect(queryItems).toHaveBeenCalledOnce();
    expect(container.textContent).toContain("内容任务未能完成");
    expect(container.textContent).not.toContain("Retried item page");

    await act(async () => { await vi.advanceTimersByTimeAsync(2_000); });
    await flushMicrotasks(8);
    expect(queryItems).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("Retried item page");

    await act(async () => { await vi.advanceTimersByTimeAsync(8_000); });
    await flushMicrotasks(8);
    expect(queryItems).toHaveBeenCalledTimes(2);
  });

  it("keeps a superseded terminal refresh silent when the Sheet closes", async () => {
    const run = contentRun({ id: "content-run-close-superseded", status: "completed", revision: 2, completedCount: 1, completedAt: 2 });
    let resolveRefresh: (result: ContentRefreshResult) => void = () => undefined;
    const refresh = vi.fn(() => new Promise<ContentRefreshResult>((resolve) => { resolveRefresh = resolve; }));
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview());
    vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(run as never);
    vi.spyOn(tauriApi, "getContentRun").mockResolvedValue(run as never);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue({ runId: run.id, items: [], nextCursor: null, hasMore: false });
    function ClosableHarness() {
      const [open, setOpen] = useState(true);
      return open ? <ContentUnderstandingSheet open detail={detail()} t={t} onClose={() => setOpen(false)} onRefreshAuthoritativeContentState={refresh} /> : null;
    }

    await act(async () => root.render(createElement(ClosableHarness)));
    await flush();
    await act(async () => findButton("预览本地提取").click());
    await flush();
    await act(async () => findButton("确认并启动").click());
    await vi.waitFor(() => expect(refresh).toHaveBeenCalledOnce());

    const closeButton = document.querySelector<HTMLButtonElement>('[aria-label="关闭"]');
    expect(closeButton).toBeTruthy();
    await act(async () => closeButton?.click());
    resolveRefresh({ status: "superseded" });
    await flush(8);

    expect(container.textContent).toBe("");
    expect(container.textContent).not.toContain("内容任务未能完成");
  });

  it("does not write a pending poll after the sheet is closed", async () => {
    const run = contentRun({ status: "running", revision: 1 });
    let resolvePoll: (value: any) => void = () => undefined;
    const pendingPoll = new Promise<any>((resolve) => { resolvePoll = resolve; });
    vi.spyOn(tauriApi, "previewContent").mockResolvedValue(contentPreview());
    vi.spyOn(tauriApi, "startContentRun").mockResolvedValue(run);
    vi.spyOn(tauriApi, "getContentRun").mockReturnValue(pendingPoll);
    vi.spyOn(tauriApi, "queryContentRunItems").mockResolvedValue({ runId: run.id, items: [], nextCursor: null, hasMore: false });
    function ClosableHarness() {
      const [open, setOpen] = useState(true);
      return open ? <ContentUnderstandingSheet open detail={detail()} t={t} onClose={() => setOpen(false)} /> : null;
    }

    await act(async () => root.render(createElement(ClosableHarness)));
    await flush();
    await act(async () => findButton("预览本地提取").click());
    await flush();
    await act(async () => findButton("确认并启动").click());
    await flush(6);
    const closeButton = document.querySelector<HTMLButtonElement>('[aria-label="关闭"]');
    expect(closeButton).toBeTruthy();
    await act(async () => closeButton?.click());
    resolvePoll(contentRun({ status: "completed", revision: 2, completedCount: 1, completedAt: 2 }));
    await flush(6);

    expect(container.textContent).toBe("");
  });
});
