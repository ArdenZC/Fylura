// @vitest-environment happy-dom

import { afterEach, describe, expect, it, vi } from "vitest";
import type { FileWorkspaceApi } from "../src/api/fileWorkspaceApi";
import { FileWorkspaceController } from "../src/fileWorkspace";
import { adaptLibraryCollection, adaptLibrarySummary } from "../src/views/fileLibrary/presentation/adapters";
import type { FileLibrarySummary } from "../src/types/domain";
import type {
  BrowseEntry,
  BrowsePage,
  PreviewCapabilities,
  PreviewHostKind,
  PreviewSnapshot,
  PreviewSourceRef
} from "../src/types/fileWorkspace";
import { QUERY_SCAN_PAGE_BATCH, scanNextBrowsePages } from "../src/views/fileLibrary/browse/browseSourceOwner";
import {
  PreviewExperienceController,
  type PreviewPinnedHandoff
} from "../src/views/fileLibrary/preview/previewExperienceController";
import { previewSourceFromEntry } from "../src/views/fileLibrary/preview/previewSource";
import {
  createPreviewSiblingNavigation,
  previewSiblingNavigationState
} from "../src/views/fileLibrary/preview/previewSiblingNavigation";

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

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((resolvePromise) => {
    resolve = resolvePromise;
  });
  return { promise, resolve };
}

function makeSnapshot(
  previewId: string,
  requestId: string,
  source: PreviewSnapshot["source"],
  state: PreviewSnapshot["state"] = "idle",
  hostKind: PreviewHostKind = "zen_floating"
): PreviewSnapshot {
  return {
    previewId,
    sessionId: previewId,
    requestId,
    source,
    hostKind,
    state,
    effectiveCapabilities: capabilities
  };
}

function makePreviewApi({ deferSwitch = false } = {}) {
  const records = new Map<string, PreviewSnapshot>();
  let nextPreviewId = 1;
  const starts: Array<{
    previewId: string;
    requestId: string;
    source: PreviewSourceRef;
    hostKind: PreviewHostKind;
    deferred: ReturnType<typeof deferred<PreviewSnapshot>>;
  }> = [];
  const switches: Array<{
    previewId: string;
    requestId: string;
    source: PreviewSourceRef;
    deferred: ReturnType<typeof deferred<PreviewSnapshot>>;
  }> = [];
  const createCalls: Array<{
    previewId: string;
    source: PreviewSourceRef;
    hostKind: PreviewHostKind;
  }> = [];
  const cancelCalls: string[] = [];
  const disposeCalls: string[] = [];
  const api: FileWorkspaceApi = {
    browseOpen: async () => { throw new Error("unused"); },
    browseRestore: async () => { throw new Error("unused"); },
    locationBrowse: async () => { throw new Error("unused"); },
    browseStartEnumeration: async () => ({ sessionId: "session", requestId: "request", enumerationId: "enumeration", entries: [], completion: "complete" }),
    browseNextPage: async () => ({ sessionId: "session", requestId: "request", enumerationId: "enumeration", entries: [], completion: "complete" }),
    browseCancel: async () => undefined,
    browseReleasePage: async () => undefined,
    browseReleasePath: async () => undefined,
    browseRetainPath: async () => undefined,
    browseDispose: async () => undefined,
    locationList: async () => [],
    changeStart: async () => ({ monitorId: "monitor", sessionId: "session", pathRef: { id: "path" } }),
    changePending: async () => null,
    changeRefresh: async () => ({ sessionId: "session", requestId: "request", enumerationId: "enumeration", entries: [], completion: "complete" }),
    changeDispose: async () => undefined,
    readEligibility: async ({ source }) => ({ source, eligibility: "eligible" }),
    thumbnailRequest: async () => ({ cacheKey: "cache", bytes: new Uint8Array() }),
    thumbnailCancel: async () => true,
    previewCreate: async ({ requestId, source, hostKind }) => {
      const previewId = `preview-${nextPreviewId}`;
      nextPreviewId += 1;
      const snapshot = makeSnapshot(previewId, requestId, source, "idle", hostKind);
      records.set(snapshot.previewId, snapshot);
      createCalls.push({ previewId, source, hostKind });
      return snapshot;
    },
    previewSnapshot: async ({ previewId }) => records.get(previewId) ?? makeSnapshot(previewId, "missing", { kind: "managed", fileId: "missing" }),
    previewStart: async ({ previewId }) => {
      const current = records.get(previewId);
      if (!current) throw new Error("preview_missing");
      const pending = deferred<PreviewSnapshot>();
      starts.push({
        previewId,
        requestId: current.requestId,
        source: current.source,
        hostKind: current.hostKind,
        deferred: pending
      });
      return pending.promise;
    },
    previewCancel: async ({ previewId }) => {
      cancelCalls.push(previewId);
      return true;
    },
    previewDispose: async ({ previewId }) => {
      disposeCalls.push(previewId);
      records.delete(previewId);
      return true;
    },
    previewSwitchSource: async ({ previewId, requestId, source }) => {
      const current = records.get(previewId);
      if (current === undefined) throw new Error("preview_missing");
      if (deferSwitch) {
        const pending = deferred<PreviewSnapshot>();
        switches.push({ previewId, requestId, source, deferred: pending });
        return pending.promise;
      }
      const next = makeSnapshot(previewId, requestId, source, "resolving", current.hostKind);
      records.set(previewId, next);
      return next;
    },
    previewAssetRequest: async () => { throw new Error("unused"); }
  };
  function resolveStart(pending: (typeof starts)[number], state: PreviewSnapshot["state"] = "ready") {
    pending.deferred.resolve(makeSnapshot(
      pending.previewId,
      pending.requestId,
      pending.source,
      state,
      pending.hostKind
    ));
  }

  function resolveSwitch(pending: (typeof switches)[number]) {
    const current = records.get(pending.previewId);
    if (current === undefined) throw new Error("preview_missing");
    const next = makeSnapshot(
      pending.previewId,
      pending.requestId,
      pending.source,
      "resolving",
      current.hostKind
    );
    records.set(pending.previewId, next);
    pending.deferred.resolve(next);
  }

  function getBackendPreview(previewId: string) {
    return records.get(previewId);
  }

  return {
    api,
    starts,
    switches,
    createCalls,
    cancelCalls,
    disposeCalls,
    resolveStart,
    resolveSwitch,
    getBackendPreview
  };
}

function summary(id: string): FileLibrarySummary {
  return {
    id,
    name: `${id}.txt`,
    extension: "txt",
    displayDirectory: "Documents",
    size: 12,
    modifiedAt: 1,
    createdAt: 1,
    isDirectory: false,
    fileType: "text",
    purpose: "document",
    lifecycle: "active",
    risk: "low",
    confidence: 1,
    isDuplicate: false,
    requiresReview: false,
    isStale: false,
    tags: [],
    tagCount: 0
  };
}

function source(id: string, snapshotRevision = 1) {
  return previewSourceFromEntry(
    adaptLibrarySummary(summary(id)),
    adaptLibraryCollection({ queryFingerprint: "query", snapshotRevision })
  )!;
}

async function flush() {
  for (let index = 0; index < 8; index += 1) await Promise.resolve();
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("W3-03 pinned Preview and bounded sibling navigation", () => {
  it("keeps transient Details open across Pin and Unpin, then resets on source and session boundaries", async () => {
    const fixture = makePreviewApi();
    const workspace = new FileWorkspaceController(fixture.api);
    const controller = new PreviewExperienceController(workspace, undefined, () => true);
    const current = source("file-a");
    const next = source("file-b");
    const trigger = document.body.appendChild(document.createElement("button"));

    controller.open(current, trigger);
    await flush();
    controller.setDetailsOpen(true);
    expect(controller.getState().detailsOpen).toBe(true);

    await expect(controller.pin()).resolves.toBe(true);
    expect(controller.getState().detailsOpen).toBe(true);
    controller.close("unpin");
    expect(controller.getState().detailsOpen).toBe(true);

    controller.observeSource(next);
    await flush();
    expect(controller.getState().detailsOpen).toBe(false);

    controller.setDetailsOpen(true);
    controller.close("button");
    expect(controller.getState().detailsOpen).toBe(false);
    controller.open(current, trigger);
    expect(controller.getState().detailsOpen).toBe(false);
    controller.close("button");
  });

  it("stages truthful Pinned backend identity before committing the Context handoff", async () => {
    const fixture = makePreviewApi();
    const handoffs: PreviewPinnedHandoff[] = [];
    const workspace = new FileWorkspaceController(fixture.api);
    const controller = new PreviewExperienceController(workspace, undefined, (handoff) => {
      handoffs.push(handoff);
      return true;
    });
    const current = source("file-a");
    const trigger = document.body.appendChild(document.createElement("button"));

    expect(controller.open(current, trigger)).toBe(true);
    await flush();
    const previewId = controller.getState().previewId;
    expect(previewId).toBe("preview-1");
    expect(fixture.createCalls.map((call) => call.hostKind)).toEqual(["zen_floating"]);

    await expect(controller.pin()).resolves.toBe(true);
    expect(controller.getState().host).toBe("pinned");
    expect(controller.getState().previewId).toBe("preview-2");
    expect(handoffs).toHaveLength(1);
    expect(handoffs[0]).toEqual(expect.objectContaining({
      fromHost: "zen_floating",
      toHost: "zen_pinned",
      previewId,
      stagedPreviewId: "preview-2",
      source: { kind: "managed", fileId: "file-a" }
    }));
    expect(JSON.stringify(handoffs[0])).not.toContain("path");
    expect(fixture.createCalls.map((call) => call.hostKind)).toEqual(["zen_floating", "zen_pinned"]);
    expect(fixture.starts).toHaveLength(2);
    expect(fixture.disposeCalls).toEqual([previewId]);
    expect(fixture.cancelCalls).toEqual([previewId]);

    fixture.resolveStart(fixture.starts[1]!);
    await flush();
    expect(controller.getState().host).toBe("pinned");
    expect(controller.getState().snapshot?.source).toEqual(current.previewSource);
    expect(controller.getState().snapshot?.hostKind).toBe("zen_pinned");
    expect(fixture.getBackendPreview("preview-2")?.hostKind).toBe("zen_pinned");

    // A superseded Floating completion is deliberately late and must not
    // publish over the accepted Pinned snapshot.
    fixture.resolveStart(fixture.starts[0]!);
    await flush();
    expect(controller.getState().snapshot?.source).toEqual(current.previewSource);
    expect(controller.getState().snapshot?.hostKind).toBe("zen_pinned");

    controller.close("unpin");
    await flush();
    expect(fixture.createCalls).toHaveLength(3);
    expect(fixture.createCalls[2]?.hostKind).toBe("zen_floating");
    expect(controller.getState().host).toBe("floating");
    expect(fixture.disposeCalls).toEqual([previewId, "preview-2"]);
  });

  it("rejects a failed handoff without changing the Floating host", async () => {
    const fixture = makePreviewApi();
    const workspace = new FileWorkspaceController(fixture.api);
    const controller = new PreviewExperienceController(workspace, undefined, () => false);
    const current = source("file-a");
    const trigger = document.body.appendChild(document.createElement("button"));

    controller.open(current, trigger);
    await flush();
    await expect(controller.pin()).resolves.toBe(false);
    expect(controller.getState().host).toBe("floating");
    expect(controller.getState().previewId).toBe("preview-1");
    expect(fixture.createCalls.map((call) => call.hostKind)).toEqual(["zen_floating", "zen_pinned"]);
    expect(fixture.disposeCalls).toEqual(["preview-2"]);
    expect(fixture.getBackendPreview("preview-1")).toEqual(expect.objectContaining({ hostKind: "zen_floating" }));
    controller.close("button");
  });

  it("freezes the pinned source when the external focus owner changes", async () => {
    const fixture = makePreviewApi();
    const workspace = new FileWorkspaceController(fixture.api);
    const controller = new PreviewExperienceController(workspace, undefined, () => true);
    const current = source("file-a");
    const trigger = document.body.appendChild(document.createElement("button"));

    controller.open(current, trigger);
    await flush();
    await expect(controller.pin()).resolves.toBe(true);
    fixture.resolveStart(fixture.starts[1]!);
    await flush();

    controller.observeSource(null);
    await flush();
    const state = controller.getState();
    expect(state.visible).toBe(true);
    expect(state.host).toBe("pinned");
    expect(state.source?.previewSource).toEqual(current.previewSource);
    expect(state.snapshot?.source).toEqual(current.previewSource);
    expect(state.phase).toBe("metadata_fallback");
    expect(fixture.disposeCalls).toEqual(["preview-1"]);

    const next = source("file-b");
    controller.observeSource(next);
    await flush();
    expect(fixture.createCalls.map((call) => call.hostKind)).toEqual(["zen_floating", "zen_pinned"]);
    expect(controller.getState().host).toBe("pinned");
    expect(controller.getState().snapshot?.hostKind).toBe("zen_pinned");
    expect(controller.getState().snapshot?.source).toEqual(current.previewSource);
    expect(fixture.getBackendPreview(controller.getState().previewId!)?.hostKind).toBe("zen_pinned");
    expect(controller.getState().snapshot?.source).toEqual(current.previewSource);
    controller.close("button");
  });

  it("bounds repeated Pin while the staged Pinned session is pending", async () => {
    const fixture = makePreviewApi();
    const workspace = new FileWorkspaceController(fixture.api);
    const controller = new PreviewExperienceController(workspace, undefined, () => true);
    const current = source("file-a");
    const trigger = document.body.appendChild(document.createElement("button"));

    controller.open(current, trigger);
    await flush();
    const firstPin = controller.pin();
    const repeatedPin = controller.pin();
    await expect(firstPin).resolves.toBe(true);
    await expect(repeatedPin).resolves.toBe(true);
    expect(fixture.createCalls.map((call) => call.hostKind)).toEqual(["zen_floating", "zen_pinned"]);
    expect(fixture.disposeCalls).toEqual(["preview-1"]);
  });

  it("moves Browse query Next across an empty intermediary page", async () => {
    const entry = (id: string): BrowseEntry => ({
      ref: { kind: "ephemeral", browseSessionId: "browse-session", entryId: id },
      name: `${id}.txt`,
      displayPath: `${id}.txt`,
      kind: "file",
      materialization: "unknown"
    });
    const page = (entries: BrowseEntry[], completion: BrowsePage["completion"], nextCursor?: string): BrowsePage => ({
      sessionId: "browse-session",
      requestId: "browse-request",
      enumerationId: "browse-enumeration",
      entries,
      completion,
      ...(nextCursor === undefined ? {} : { nextCursor })
    });
    const pages = [
      page([], "partial", "cursor-b"),
      page([entry("visible-b")], "complete")
    ];
    let calls = 0;
    const result = await scanNextBrowsePages({
      loadPage: async () => pages[calls++] ?? null,
      scanEmptyPages: true,
      isCurrent: () => true,
      isPageAcceptable: (nextPage) => nextPage.sessionId === "browse-session"
        && nextPage.enumerationId === "browse-enumeration"
    });

    expect(calls).toBe(2);
    expect(result.stale).toBe(false);
    expect(result.failed).toBe(false);
    expect(result.entries.map((item) => item.ref.entryId)).toEqual(["visible-b"]);
  });

  it("yields an empty query scan at the batch boundary with a published cursor", async () => {
    const flags: boolean[] = [];
    const scan = await scanNextBrowsePages({
      scanEmptyPages: true,
      isCurrent: () => true,
      loadPage: async (moreInBatch) => {
        flags.push(moreInBatch);
        return {
          sessionId: "session", requestId: "sort", enumerationId: "enum",
          entries: [], completion: "partial", nextCursor: String(flags.length)
        };
      }
    });
    expect(scan.pages).toHaveLength(QUERY_SCAN_PAGE_BATCH);
    expect(flags).toEqual([...Array(QUERY_SCAN_PAGE_BATCH - 1).fill(true), false]);
  });

  it("fails closed when Browse query Next loses generation during the scan", async () => {
    const firstPage = deferred<BrowsePage>();
    let current = true;
    let calls = 0;
    const scanning = scanNextBrowsePages({
      loadPage: async () => {
        calls += 1;
        return firstPage.promise;
      },
      scanEmptyPages: true,
      isCurrent: () => current
    });

    firstPage.resolve({
      sessionId: "browse-session",
      requestId: "browse-request",
      enumerationId: "browse-enumeration",
      entries: [],
      completion: "partial",
      nextCursor: "cursor-next"
    });
    current = false;
    const result = await scanning;

    expect(result.stale).toBe(true);
    expect(result.failed).toBe(false);
    expect(result.entries).toHaveLength(0);
    expect(calls).toBe(1);
  });

  it("allows explicit sibling navigation while ignoring ordinary pinned focus changes", async () => {
    const fixture = makePreviewApi({ deferSwitch: true });
    const workspace = new FileWorkspaceController(fixture.api);
    const controller = new PreviewExperienceController(workspace, undefined, () => true);
    const first = source("file-a");
    const second = source("file-b");
    const third = source("file-c");
    const fourth = source("file-d");
    const trigger = document.body.appendChild(document.createElement("button"));

    controller.open(first, trigger);
    await flush();
    await expect(controller.pin()).resolves.toBe(true);
    const pinnedPreviewId = controller.getState().previewId!;
    expect(fixture.starts).toHaveLength(2);

    controller.observeSource(second);
    await flush();
    expect(fixture.switches).toHaveLength(0);
    controller.observeSource(third);
    controller.observeSource(fourth);
    await flush();
    expect(fixture.switches).toHaveLength(0);
    expect(controller.getState().source?.previewSource).toEqual(first.previewSource);
    expect(workspace.getState().previews[pinnedPreviewId]?.source).toEqual(first.previewSource);

    const navigation = createPreviewSiblingNavigation({
      source: "library",
      generation: first.generation,
      currentKey: first.key,
      currentIndex: 0,
      loadedCount: 2,
      hasMore: false,
      move: async () => {
        controller.observeSource(second);
        return true;
      }
    });
    controller.setSiblingNavigation(navigation);
    await expect(controller.moveSibling("next")).resolves.toBe(true);
    await flush();
    expect(fixture.switches).toHaveLength(1);
    expect(controller.getState().source?.previewSource).toEqual(second.previewSource);

    fixture.resolveSwitch(fixture.switches[0]!);
    await flush();
    expect(fixture.starts).toHaveLength(3);
    expect(fixture.getBackendPreview(pinnedPreviewId)?.source).toEqual(second.previewSource);
    expect(fixture.getBackendPreview(pinnedPreviewId)).toEqual(expect.objectContaining({
      source: second.previewSource,
      hostKind: "zen_pinned"
    }));
    expect(workspace.getState().previews[pinnedPreviewId]?.source).toEqual(second.previewSource);

    fixture.resolveStart(fixture.starts[2]!);
    await flush();
    expect(controller.getState().host).toBe("pinned");
    expect(controller.getState().source?.previewSource).toEqual(second.previewSource);
    expect(controller.getState().snapshot?.source).toEqual(second.previewSource);
    expect(controller.getState().snapshot?.hostKind).toBe("zen_pinned");
    expect(workspace.getState().previews[pinnedPreviewId]?.source).toEqual(second.previewSource);
    expect(workspace.getState().previews[pinnedPreviewId]?.hostKind).toBe("zen_pinned");

    // The old Floating start and the slow Pinned-A start arrive late.
    fixture.resolveStart(fixture.starts[1]!);
    fixture.resolveStart(fixture.starts[0]!);
    await flush();
    expect(controller.getState().snapshot?.source).toEqual(second.previewSource);
    expect(workspace.getState().previews[pinnedPreviewId]?.source).toEqual(second.previewSource);
    expect(fixture.getBackendPreview(pinnedPreviewId)?.source).toEqual(second.previewSource);
    expect(fixture.cancelCalls).toEqual(["preview-1"]);
    expect(fixture.disposeCalls).toEqual(["preview-1"]);
  });

  it("invalidates sibling windows by source generation and never expands hidden selection", () => {
    const current = source("file-b");
    const move = vi.fn(async () => true);
    const projection = createPreviewSiblingNavigation({
      source: "library",
      generation: current.generation,
      currentKey: current.key,
      currentIndex: 1,
      loadedCount: 3,
      hasMore: false,
      move
    });
    const state = previewSiblingNavigationState(projection, current);
    expect(state).toEqual(expect.objectContaining({ previousAvailable: true, nextAvailable: true }));
    expect(JSON.stringify(projection)).not.toContain("all_matching");
    expect(JSON.stringify(projection)).not.toContain("path");

    expect(previewSiblingNavigationState(projection, source("file-b", 2))).toBeNull();
    expect(previewSiblingNavigationState({ ...projection, currentIndex: 3 }, current)).toBeNull();
    expect(previewSiblingNavigationState({ ...projection, currentIndex: 2, loadedCount: 3, hasMore: true }, current)?.nextAvailable).toBe(true);
  });

  it.each(["advance", "changed-generation", "close", "declined", "expired"] as const)(
    "coalesces repeated direction keys only for the adjacent live projection (%s)", async (mode) => {
      const fixture = makePreviewApi();
      const controller = new PreviewExperienceController(new FileWorkspaceController(fixture.api));
      const first = source("turn-a");
      const second = { ...source("turn-b"),
        generation: mode === "changed-generation" ? "another" : first.generation };
      const move = deferred<boolean>();
      const nextMove = vi.fn(() => true);
      const nav = createPreviewSiblingNavigation({
        source: first.source, currentKey: first.key, generation: first.generation,
        currentIndex: 0, loadedCount: 3, hasMore: true, move: () => move.promise
      });
      const now = vi.spyOn(performance, "now").mockReturnValue(1000);
      try {
        controller.open(first, null);
        await flush();
        controller.setSiblingNavigation(nav);
        const moving = controller.moveSibling("next");
        for (let i = 0; i < 5; i++) await controller.moveSibling("next");
        await controller.moveSibling("previous");
        expect(nextMove).not.toHaveBeenCalled();
        if (mode === "close") controller.close();
        if (mode === "expired") now.mockReturnValue(1600);
        move.resolve(mode !== "declined");
        await moving;
        // A list owner may publish focus and neighbors after its promise settles.
        controller.observeSource(second);
        controller.setSiblingNavigation({ ...nav, currentKey: second.key, currentIndex: 1,
          generation: second.generation, move: nextMove });
        await flush();
        expect(nextMove.mock.calls).toEqual(mode === "advance" ? [["previous"]] : []);
        expect(controller.getState().navigationBusy).toBe(false);
      } finally {
        now.mockRestore();
        controller.close();
      }
    }
  );

  it.each(["neither", "focus", "projection"] as const)(
    "keeps the last arrow after the owner settles with %s published", async (published) => {
      const fixture = makePreviewApi();
      const controller = new PreviewExperienceController(new FileWorkspaceController(fixture.api));
      const first = source("turn-a");
      const second = source("turn-b");
      const owner = deferred<boolean>();
      const firstMove = vi.fn(() => owner.promise);
      const nextMove = vi.fn(() => true);
      const nav = createPreviewSiblingNavigation({
        source: first.source, currentKey: first.key, generation: first.generation,
        currentIndex: 0, loadedCount: 3, hasMore: false, move: firstMove
      });
      const updated = { ...nav, currentKey: second.key, currentIndex: 1, move: nextMove };
      try {
        controller.open(first, null);
        await flush();
        controller.setSiblingNavigation(nav);
        const moving = controller.moveSibling("next");
        await controller.moveSibling("next");
        owner.resolve(true);
        await moving;
        if (published === "focus") controller.observeSource(second);
        if (published === "projection") controller.setSiblingNavigation(updated);
        await flush();
        await controller.moveSibling("next");
        await controller.moveSibling("previous");
        expect(firstMove).toHaveBeenCalledTimes(1);
        expect(nextMove).not.toHaveBeenCalled();
        expect(controller.getState().navigationBusy).toBe(true);
        if (published !== "focus") controller.observeSource(second);
        if (published !== "projection") controller.setSiblingNavigation(updated);
        await flush();
        expect(nextMove.mock.calls).toEqual([["previous"]]);
        expect(controller.getState().navigationBusy).toBe(false);
      } finally {
        controller.close();
      }
    }
  );

  it.each(["ready", "expired", "close", "different-index"] as const)(
    "accepts the first repeat after a synchronous move only at the matching cursor (%s)", async (mode) => {
      vi.useFakeTimers();
      const controller = new PreviewExperienceController(new FileWorkspaceController(makePreviewApi().api));
      const first = source("sync-a");
      const second = source("sync-b");
      const move = vi.fn(() => true);
      const next = vi.fn(() => false);
      const nav = createPreviewSiblingNavigation({
        source: first.source, currentKey: first.key, generation: first.generation,
        currentIndex: 0, loadedCount: 3, hasMore: false, move
      });
      try {
        controller.open(first, null);
        await flush();
        controller.setSiblingNavigation(nav);
        await controller.moveSibling("next");
        expect(controller.getState()).toMatchObject({ navigationBusy: false, awaitingSibling: true });
        await controller.moveSibling("previous");
        expect(controller.getState().navigationBusy).toBe(true);
        vi.advanceTimersByTime(300);
        await controller.moveSibling("next");
        await flush();
        vi.advanceTimersByTime(110);
        expect(move).toHaveBeenCalledTimes(1);
        expect(controller.getState().navigationBusy).toBe(true);
        if (mode === "expired") vi.advanceTimersByTime(300);
        if (mode === "close") controller.close();
        if (mode === "expired" || mode === "close") {
          expect(controller.getState().navigationBusy).toBe(false);
        }
        controller.observeSource(second);
        controller.setSiblingNavigation({
          ...nav, currentKey: second.key, currentIndex: mode === "different-index" ? 2 : 1, move: next
        });
        await flush();
        expect(next.mock.calls).toEqual(mode === "ready" ? [["next"]] : []);
        expect(controller.getState().navigationBusy).toBe(false);
        expect(controller.getState().awaitingSibling).toBe(false);
      } finally {
        controller.close();
        vi.useRealTimers();
      }
    }
  );

  it.each(["repeat", "leave"] as const)("expires an old key independently of a late pinned cursor (%s)", async mode => {
    vi.useFakeTimers();
    const fixture = makePreviewApi();
    const controller = new PreviewExperienceController(new FileWorkspaceController(fixture.api), undefined, () => true);
    const first = source("pinned-a"), second = source("pinned-b");
    const owner = deferred<boolean>();
    const move = vi.fn(() => owner.promise);
    const next = vi.fn(() => false);
    const nav = createPreviewSiblingNavigation({
      source: first.source, currentKey: first.key, generation: first.generation,
      currentIndex: 0, loadedCount: 3, hasMore: false, move
    });
    try {
      controller.open(first, null);
      await flush();
      expect(await controller.pin()).toBe(true);
      controller.setSiblingNavigation(nav);
      const moving = controller.moveSibling("next");
      await controller.moveSibling("next");
      vi.advanceTimersByTime(500);
      owner.resolve(true);
      await moving;
      await flush();
      expect(controller.getState()).toMatchObject({ awaitingSibling: true, navigationBusy: false });
      if (mode === "repeat") {
        await controller.moveSibling("previous");
        controller.observeSource(second);
        controller.setSiblingNavigation({ ...nav, currentKey: second.key, currentIndex: 1, move: next });
      } else {
        vi.advanceTimersByTime(401);
        controller.observeSource(source("unrelated"));
        controller.observeSource(null);
        expect(controller.getState().source?.key).toBe(first.key);
        expect(fixture.switches).toHaveLength(0);
      }
      await flush();
      expect(move).toHaveBeenCalledTimes(1);
      expect(next.mock.calls).toEqual(mode === "repeat" ? [["previous"]] : []);
      expect(controller.getState().awaitingSibling).toBe(false);
    } finally {
      controller.close();
      vi.useRealTimers();
    }
  });

  it("delegates navigation to the owner and serializes the busy state", async () => {
    const fixture = makePreviewApi();
    const workspace = new FileWorkspaceController(fixture.api);
    const controller = new PreviewExperienceController(workspace);
    const current = source("file-a");
    const trigger = document.body.appendChild(document.createElement("button"));
    const move = deferred<boolean>();
    const projection = createPreviewSiblingNavigation({
      source: "library",
      generation: current.generation,
      currentKey: current.key,
      currentIndex: 0,
      loadedCount: 2,
      hasMore: false,
      move: () => move.promise
    });

    controller.open(current, trigger);
    await flush();
    controller.setSiblingNavigation(projection);
    const moving = controller.moveSibling("next");
    await flush();
    expect(controller.getState().navigationBusy).toBe(true);
    move.resolve(true);
    await expect(moving).resolves.toBe(true);
    expect(controller.getState().navigationBusy).toBe(false);
    controller.close("button");
  });
});
