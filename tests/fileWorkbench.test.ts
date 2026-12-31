import { restorePane } from "../src/views/fileLibrary/workbench/useWorkbenchSession";
import { serializeWorkspaceRestoreMetadata } from "../src/fileWorkspace/workspaceSession";
import { describe, expect, it, vi } from "vitest";
import { currentWorkbenchBrowsePath, FileWorkbenchModel, workbenchTargetKey } from "../src/views/fileLibrary/workbench/workbenchModel";
import { FileLibraryExperienceController } from "../src/views/fileLibrary/fileLibraryExperience";
import {
  FileWorkspaceController,
  type FileWorkspaceApi,
} from "../src/fileWorkspace";
import {
  createFileLibraryProjection,
  cloneFileQuerySpec,
  defaultFileLibraryQuerySpec,
} from "../src/store/useFileLibraryV2Store";
import { tauriApi } from "../src/api/tauriApi";
import type {
  FileLibraryDetail,
  FileQueryResponseV2,
} from "../src/types/domain";
import { pathCrumbs } from "../src/views/fileLibrary/workbench/PathBar";
import {
  hasWorkbenchToRestore,
  parsePersistedWorkbench,
  readPersistedWorkbench,
  readNamedWorkspaces,
  writeNamedWorkspaces,
  serializeWorkbenchSnapshot,
  writePersistedWorkbench,
} from "../src/views/fileLibrary/workbench/workbenchPersistence";

const defer = <T>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
};

describe("U2 independent workspace instances", () => {
  it("never restores or suspends over a newer handoff while waiting for a hidden pane to resume", async () => {
    const controller = new FileLibraryExperienceController();
    const pending = defer<boolean>();
    vi.spyOn(controller, "resume").mockReturnValueOnce(pending.promise);
    const restore = vi.spyOn(controller, "restoreBrowse");
    const suspend = vi.spyOn(controller, "suspend");
    const saved = { id: "p", path: "C:/prior", restore: serializeWorkspaceRestoreMetadata({
      kind: "browse", platform: "windows", routingHint: "C:/prior", displayHint: "prior",
    }) };
    expect(saved.restore).not.toBeNull();
    const restoring = restorePane(controller, saved, false, () => false);
    controller.workspace.session.invalidateRequests();
    pending.resolve(true);
    expect(await restoring).toBeNull();
    expect(restore).not.toHaveBeenCalled();
    expect(suspend).not.toHaveBeenCalled();
    await controller.dispose();
  });

  it("does not republish unchanged pane geometry during restoration", async () => {
    const root = new FileLibraryExperienceController();
    const model = new FileWorkbenchModel(root);
    const tab = model.getSnapshot().tabs[0];
    const changed = vi.fn();
    model.subscribe(changed);
    model.setPaneCount(tab.id, 1);
    model.setLayout(tab.id, "columns");
    model.setSizes(tab.id, "columnSizes", [...tab.columnSizes]);
    model.setSizes(tab.id, "rowSizes", [...tab.rowSizes]);
    model.activate(tab.id, tab.activePaneId);
    expect(changed).not.toHaveBeenCalled();
    model.setPaneCount(tab.id, 4);
    model.setLayout(tab.id, "columns");
    model.setPaneCount(tab.id, 4);
    expect(tab.layout).toBe("grid");
    model.setSizes(tab.id, "rowSizes", [1, 2]);
    model.activate(tab.id, tab.panes[1].id);
    expect(changed).toHaveBeenCalledTimes(5);
    await model.dispose();
    await root.dispose();
  });

  it("distinguishes an empty workbench from a pending restore without migrating in render", () => {
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: vi.fn(),
      removeItem: vi.fn()
    } as unknown as Storage;
    expect(hasWorkbenchToRestore(storage)).toBe(false);
    for (const key of ["zen-canvas:file-library-workbench:v1", "fylura:file-library-workbench:v1"]) {
      values.set(key, "invalid");
      expect(hasWorkbenchToRestore(storage)).toBe(true);
      values.clear();
    }
    expect(storage.setItem).not.toHaveBeenCalled();
    expect(storage.removeItem).not.toHaveBeenCalled();
    expect(hasWorkbenchToRestore({ getItem: () => { throw new Error("blocked"); } } as unknown as Storage)).toBe(true);
  });

  it("does not expose a stale pane route as the current Browse path", () => {
    const currentTarget = {
      kind: "browse" as const,
      location: { kind: "managed" as const, scanRootId: "current-root" },
      pathRef: { id: "current-path" },
    };
    const previousTarget = {
      kind: "browse" as const,
      location: { kind: "managed" as const, scanRootId: "previous-root" },
      pathRef: { id: "previous-path" },
    };

    expect(currentWorkbenchBrowsePath("C:/Previous/Folder", workbenchTargetKey(previousTarget), currentTarget)).toBeNull();
    expect(currentWorkbenchBrowsePath("", workbenchTargetKey(currentTarget), currentTarget)).toBeNull();
    expect(currentWorkbenchBrowsePath("C:/Current/Folder", workbenchTargetKey(currentTarget), currentTarget)).toBe("C:/Current/Folder");
  });

  it("retains each tab and pane's controller, history presentation and selection, then disposes only the closed tab", async () => {
    const root = new FileLibraryExperienceController();
    const model = new FileWorkbenchModel(root);
    const first = model.getSnapshot().tabs[0];
    first.panes[0].controller.setViewMode("grid");
    first.panes[0].projection.useFileLibrarySelectionStore
      .getState()
      .setExplicit(["first-file"]);
    const second = model.newTab()!;
    const secondController = second.panes[0].controller;
    second.panes[0].projection.useFileLibrarySelectionStore
      .getState()
      .setExplicit(["other-file"]);
    model.setPaneCount(second.id, second.paneCount === 1 ? 2 : 1);
    const right = second.panes[1];
    right.controller.setViewMode("list");
    model.updatePath(right.id, "C:/Destination");
    model.activate(first.id);
    expect(
      first.panes[0].controller.getState().workspace.session.presentation
        .viewMode,
    ).toBe("grid");
    expect(
      first.panes[0].projection.useFileLibrarySelectionStore.getState()
        .selection,
    ).toEqual({ kind: "explicit", fileIds: ["first-file"] });
    model.activate(second.id, right.id);
    model.setPaneCount(second.id, second.paneCount === 1 ? 2 : 1);
    model.setPaneCount(second.id, second.paneCount === 1 ? 2 : 1);
    expect(second.panes[1]).toBe(right);
    expect(right.path).toBe("C:/Destination");
    expect(right.controller).not.toBe(secondController);
    const dispose = vi.spyOn(secondController, "dispose");
    await model.close(second.id);
    expect(dispose).toHaveBeenCalledOnce();
    expect(model.getSnapshot().activeTabId).toBe(first.id);
    expect(root.getState().workspace.session.disposed).toBe(false);
    await model.dispose();
    await root.dispose();
  });

  it("bounds tab ownership and always leaves a usable tab after closing the last one", async () => {
    const root = new FileLibraryExperienceController();
    const model = new FileWorkbenchModel(root);
    for (let i = 0; i < 7; i++) expect(model.newTab()).not.toBeNull();
    expect(model.newTab()).toBeNull();
    for (const tab of [...model.getSnapshot().tabs]) await model.close(tab.id);
    expect(model.getSnapshot().tabs).toHaveLength(1);
    expect(
      model.getSnapshot().tabs[0].panes[0].controller.getState().workspace
        .session.disposed,
    ).toBe(false);
    await model.dispose();
    await root.dispose();
  });

  it("persists tab order, each pane path, dual state and active focus without write authority", async () => {
    const root = new FileLibraryExperienceController();
    const model = new FileWorkbenchModel(root);
    const first = model.getSnapshot().tabs[0]!;
    model.setPaneCount(first.id, 2);
    const firstLeft = first.panes[0]!;
    const firstRight = first.panes[1]!;
    const second = model.newTab()!;
    model.setPaneCount(second.id, second.paneCount === 1 ? 2 : 1);
    const secondRight = second.panes[1]!;
    const setBrowse = (pane: typeof firstLeft, path: string) => {
      model.updatePath(pane.id, path);
      pane.controller.workspace.session.navigate(
        { kind: "browse", location: { kind: "managed", scanRootId: `root-${path}` }, pathRef: { id: `session-ref-${path}` } },
        { restoreLocator: { kind: "browse", platform: "windows", routingHint: path, displayHint: path } },
      );
    };
    setBrowse(firstLeft, "C:/First/Left");
    setBrowse(firstRight, "C:/First/Right");
    setBrowse(second.panes[0]!, "C:/Second/Left");
    setBrowse(secondRight, "C:/Second/Right");
    model.activate(second.id, secondRight.id);

    const serialized = serializeWorkbenchSnapshot(model.getSnapshot(), "windows");
    expect(serialized).not.toBeNull();
    expect(serialized!.tabs.map((tab) => tab.panes.map((pane) => pane.path))).toEqual([
      ["C:/First/Left", "C:/First/Right"],
      ["C:/Second/Left", "C:/Second/Right"],
    ]);
    expect(serialized!.tabs.map((tab) => tab.paneCount)).toEqual([2, 2]);
    expect(serialized!.tabs[1]!.activePaneIndex).toBe(1);
    expect(serialized!.activeTabIndex).toBe(1);
    expect(JSON.stringify(serialized)).not.toMatch(/ticket|previewId|transferAuthority|permissionToken/i);

    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => { values.set(key, value); },
      removeItem: (key: string) => { values.delete(key); },
    } as unknown as Storage;
    const preset = { name: "Research", snapshot: serialized! };
    expect(readNamedWorkspaces(storage)).toEqual([]);
    expect(writeNamedWorkspaces([preset], storage)).toBe(true);
    expect(readNamedWorkspaces(storage)).toEqual([preset]);
    expect(readPersistedWorkbench(storage)).toBeNull();
    expect(writeNamedWorkspaces([preset, { ...preset, name: "research" }], storage)).toBe(false);
    expect(writeNamedWorkspaces([{ ...preset, name: " " }], storage)).toBe(false);
    const unsafe = { ...serialized!, pendingTransfer: { ticket: "expired" } };
    expect(writeNamedWorkspaces([{ ...preset, snapshot: unsafe }], storage)).toBe(false);
    expect(readNamedWorkspaces(storage)).toEqual([preset]);
    expect(readNamedWorkspaces({ getItem: () => JSON.stringify([{ ...preset, snapshot: unsafe }]) } as unknown as Storage)).toBeNull();
    expect(writeNamedWorkspaces([preset], { setItem: () => { throw new Error("quota"); } } as unknown as Storage)).toBe(false);
    values.set("zen-canvas:file-library-workbench:v1", JSON.stringify(serialized));
    expect(readPersistedWorkbench(storage)).toEqual(serialized);
    expect(values.has("fylura:file-library-workbench:v1")).toBe(true);
    expect(values.has("zen-canvas:file-library-workbench:v1")).toBe(false);
    expect(writePersistedWorkbench(serialized, storage)).toBe(true);
    expect(readPersistedWorkbench(storage)).toEqual(serialized);
    expect(parsePersistedWorkbench({ ...serialized!, staleTransferTicket: "forbidden" })).toBeNull();
    await model.dispose();
    await root.dispose();
  });

  it("keeps four independent pane instances through 4→1→3→4 and restores bounded layout preferences", async () => {
    const root = new FileLibraryExperienceController();
    const model = new FileWorkbenchModel(root);
    const tab = model.getSnapshot().tabs[0];
    model.setPaneCount(tab.id, 4);
    const original = [...tab.panes];
    original.forEach((pane, i) => {
      pane.controller.setViewMode(i % 2 ? "grid" : "list");
      pane.projection.useFileLibrarySelectionStore.getState().setExplicit([`file-${i}`]);
    });
    model.activate(tab.id, original[3].id);
    model.setPaneCount(tab.id, 1);
    expect(tab.activePaneId).toBe(original[0].id);
    model.setPaneCount(tab.id, 3);
    model.setPaneCount(tab.id, 4);
    expect(tab.panes).toEqual(original);
    expect(tab.layout).toBe("grid");
    original.forEach((pane, i) => {
      expect(pane.projection.useFileLibrarySelectionStore.getState().selection).toEqual({ kind: "explicit", fileIds: [`file-${i}`] });
      expect(pane.controller.getState().workspace.session.presentation.viewMode).toBe(i % 2 ? "grid" : "list");
    });
    model.setSizes(tab.id, "columnSizes", [1.4, 0.6, 1, 1]);
    model.setSizes(tab.id, "rowSizes", [0.7, 1.3]);
    model.activate(tab.id, original[3].id);
    const saved = serializeWorkbenchSnapshot(model.getSnapshot(), "windows")!;
    expect(saved.version).toBe(2);
    expect(parsePersistedWorkbench(JSON.parse(JSON.stringify(saved)))).toEqual(saved);
    expect(saved.tabs[0]).toMatchObject({ paneCount: 4, layout: "grid", activePaneIndex: 3, columnSizes: [1.4, 0.6, 1, 1], rowSizes: [0.7, 1.3] });
    model.setPaneCount(tab.id, 5);
    expect(tab.paneCount).toBe(4);
    model.movePane(tab.id, original[3].id, -1);
    expect(tab.panes[2]).toBe(original[3]);
    const dispose = vi.spyOn(original[3].controller, "dispose");
    await model.closePane(tab.id, original[3].id);
    expect(dispose).toHaveBeenCalledOnce();
    expect(tab.paneCount).toBe(3);
    expect(tab.panes).not.toContain(original[3]);
    await model.dispose(); await root.dispose();
  });

  it.each([false, true])("migrates legacy dual=%s without discarding the hidden second pane or other tabs", (dual) => {
    const pane = (id: string) => ({ id, path: `C:/${id}`, restore: null });
    const saved = parsePersistedWorkbench({ version: 1, activeTabIndex: 1, tabs: [
      { id: "first", panes: [pane("a")], activePaneIndex: 0, dual: false },
      { id: "second", panes: [pane("b"), pane("c")], activePaneIndex: dual ? 1 : 0, dual },
    ] })!;
    expect(saved.version).toBe(2);
    expect(saved.activeTabIndex).toBe(1);
    expect(saved.tabs[1].panes.map((pane) => pane.path)).toEqual(["C:/b", "C:/c"]);
    expect(saved.tabs[1].paneCount).toBe(dual ? 2 : 1);
    expect(saved.tabs[1].activePaneIndex).toBe(dual ? 1 : 0);
    expect(parsePersistedWorkbench({ ...saved, tabs: [{ ...saved.tabs[1], columnSizes: [NaN, 1, 1, 1] }] })).toBeNull();
  });

  it("does not persist a stale Places path while the new Browse target is unresolved", async () => {
    const root = new FileLibraryExperienceController();
    const model = new FileWorkbenchModel(root);
    const pane = model.getSnapshot().tabs[0]!.panes[0]!;
    const target = { kind: "browse" as const, location: { kind: "managed" as const, scanRootId: "root-new" }, pathRef: { id: "new-path-ref" } };
    pane.controller.workspace.session.navigate(target);
    model.updatePath(pane.id, "C:/Old/Folder", "previous-target-key");

    const unresolved = serializeWorkbenchSnapshot(model.getSnapshot(), "windows");
    expect(unresolved!.tabs[0]!.panes[0]!.restore).toBeNull();
    expect(unresolved!.tabs[0]!.panes[0]!.path).toBe("");

    model.updatePath(pane.id, "C:/New/Folder", workbenchTargetKey(target));
    const resolved = serializeWorkbenchSnapshot(model.getSnapshot(), "windows");
    expect(resolved!.tabs[0]!.panes[0]!.restore?.locator).toMatchObject({ kind: "browse", routingHint: "C:/New/Folder" });
    expect(resolved!.tabs[0]!.panes[0]!.path).toBe("C:/New/Folder");
    await model.dispose();
    await root.dispose();
  });

  it("shares only the metadata catalog and rejects a pre-write response from another pane", async () => {
    const a = createFileLibraryProjection(), b = createFileLibraryProjection();
    a.useFileLibraryQueryStore.getState().setActiveViewId("left");
    expect(b.useFileLibraryQueryStore.getState().activeViewId).toBeNull();
    expect(a.useFileLibrarySavedViewStore).toBe(b.useFileLibrarySavedViewStore);
    const stale = defer<Awaited<ReturnType<typeof tauriApi.listUserTags>>>();
    const read = vi.spyOn(tauriApi, "listUserTags").mockReturnValueOnce(stale.promise).mockResolvedValue([]);
    const remove = vi.spyOn(tauriApi, "deleteUserTag").mockResolvedValue(true);
    try {
      const first = a.useFileLibraryTagStore.getState().load();
      const simultaneous = b.useFileLibraryTagStore.getState().load();
      await Promise.resolve();
      expect(read).toHaveBeenCalledTimes(1);
      await a.useFileLibraryTagStore.getState().remove({ id: "gone", expectedRevision: 1, confirm: true, expectedUsageCount: 0 });
      stale.resolve([]);
      await Promise.all([first, simultaneous]);
      expect(read).toHaveBeenCalledTimes(2);
      expect(b.useFileLibraryTagStore.getState().isLoading).toBe(false);
    } finally {
      read.mockRestore();
      remove.mockRestore();
    }
  });

  it("isolates concurrent Query V2 responses, deferred detail publication and all-matching selection", async () => {
    const a = createFileLibraryProjection(),
      b = createFileLibraryProjection();
    const replyA = defer<FileQueryResponseV2>(),
      replyB = defer<FileQueryResponseV2>();
    const query = vi
      .spyOn(tauriApi, "queryFileLibraryV2")
      .mockReturnValueOnce(replyA.promise)
      .mockReturnValueOnce(replyB.promise);
    a.useFileLibraryQueryStore.getState().setSpec({
      ...cloneFileQuerySpec(defaultFileLibraryQuerySpec),
      text: "A",
    });
    b.useFileLibraryQueryStore.getState().setSpec({
      ...cloneFileQuerySpec(defaultFileLibraryQuerySpec),
      text: "B",
    });
    const loadA = a.useFileLibraryResultStore.getState().loadFirstPage(),
      loadB = b.useFileLibraryResultStore.getState().loadFirstPage();
    const response = (key: string): FileQueryResponseV2 => ({
      version: 2,
      requestId: key,
      queryFingerprint: key,
      snapshotRevision: 1,
      files: [],
      totalCount: 2,
      countState: "exact",
      countToken: null,
      nextCursor: null,
      hasMore: false,
      resultState: "complete",
      scopeHealth: {
        state: "healthy",
        roots: [],
        invalidReferences: [],
        message: null,
      },
    });
    replyB.resolve(response("B"));
    await loadB;
    replyA.resolve(response("A"));
    await loadA;
    expect(query.mock.calls[0][0].requestId).not.toBe(
      query.mock.calls[1][0].requestId,
    );
    a.useFileLibrarySelectionStore.getState().selectAllMatching();
    b.useFileLibrarySelectionStore.getState().setExplicit(["B-file"]);
    expect(a.useFileLibrarySelectionStore.getState().selection).toMatchObject({
      kind: "all_matching",
      queryFingerprint: "A",
    });
    expect(b.useFileLibrarySelectionStore.getState().selection).toMatchObject({
      kind: "explicit",
      fileIds: ["B-file"],
    });
    const old = defer<FileLibraryDetail>(),
      fresh = defer<FileLibraryDetail>();
    const detail = vi
      .spyOn(tauriApi, "getFileLibraryDetail")
      .mockReturnValueOnce(old.promise)
      .mockReturnValueOnce(fresh.promise);
    const readA = a.useFileLibraryInspectorStore
        .getState()
        .loadDetail("A-file"),
      readB = b.useFileLibraryInspectorStore.getState().loadDetail("B-file");
    fresh.resolve({ id: "B-file" } as FileLibraryDetail);
    await readB;
    old.resolve({ id: "A-file" } as FileLibraryDetail);
    await readA;
    expect(a.useFileLibraryInspectorStore.getState().detail?.id).toBe("A-file");
    expect(b.useFileLibraryInspectorStore.getState().detail?.id).toBe("B-file");
    query.mockRestore();
    detail.mockRestore();
  });

  it("pauses hidden-pane monitoring, rejects delayed observer publication, and retains the Browse session", async () => {
    const monitor = defer<{
      monitorId: string;
      sessionId: string;
      pathRef: { id: string };
    }>();
    const dispose = vi.fn(async () => undefined);
    const opened = {
      sessionId: "pane-session",
      rootPathRef: { id: "root" },
      location: {
        ref: {
          kind: "ephemeral",
          browseSessionId: "pane-session",
          locationId: "location",
        },
        displayName: "Folder",
        kind: "local",
        availability: "available",
        freshness: "fresh",
        capabilities: {
          canBrowse: true,
          canReadMetadata: true,
          canWatch: true,
          canPreview: true,
          canAddToLibrary: false,
          canRequestMaterialization: false,
        },
      },
    };
    const workspace = new FileWorkspaceController({
      browseOpen: async () => opened,
      changeStart: () => monitor.promise,
      changeDispose: dispose,
      browseDispose: async () => undefined,
      browseRetainPath: async () => undefined,
      browseReleasePath: async () => undefined,
    } as unknown as FileWorkspaceApi);
    await workspace.openBrowse({
      platform: "windows",
      routingHint: "C:/Folder",
    });
    const start = workspace.startChange({ id: "root" });
    await workspace.setObservationActive(false);
    monitor.resolve({
      monitorId: "late",
      sessionId: "pane-session",
      pathRef: { id: "root" },
    });
    await expect(start).resolves.toBeNull();
    expect(dispose).toHaveBeenCalledWith({ monitorId: "late" });
    expect(workspace.getState().browse?.sessionId).toBe("pane-session");
    expect(workspace.getState().session.currentTarget?.kind).toBe("browse");
    await workspace.setObservationActive(true);
    await workspace.dispose();
  });

  it("re-admits released path history with fresh session refs and preserves view state", async () => {
    let serial = 0;
    const opened = (path: string) => ({
      sessionId: `session-${++serial}`,
      rootPathRef: { id: `root-${serial}` },
      location: {
        ref: {
          kind: "ephemeral",
          browseSessionId: `session-${serial}`,
          locationId: `location-${serial}`,
        },
        displayName: path,
        kind: "local",
        availability: "available",
        freshness: "not_applicable",
        capabilities: {
          canBrowse: true,
          canReadMetadata: true,
          canWatch: false,
          canPreview: false,
          canAddToLibrary: false,
          canRequestMaterialization: false,
        },
      },
    });
    const dispose = vi.fn(async () => undefined);
    const restore = vi.fn(async (request: any) =>
      opened(request.locator.routingHint),
    );
    const api = {
      browseOpen: async (request: any) => opened(request.routingHint),
      browseRestore: restore,
      browseDispose: dispose,
      browseRetainPath: async () => undefined,
      browseReleasePath: async () => undefined,
    } as unknown as FileWorkspaceApi;
    const workspace = new FileWorkspaceController(api);
    const a = await workspace.openBrowse({
      platform: "windows",
      routingHint: "C:/A",
    });
    workspace.session.setPresentation({ viewMode: "grid" });
    await workspace.openBrowse({ platform: "windows", routingHint: "C:/B" });
    await workspace.releaseReadmittableHistorySessions();
    expect(dispose).toHaveBeenCalledWith({ sessionId: a!.sessionId });
    const restored = await workspace.back();
    expect(restore).toHaveBeenCalledWith(
      expect.objectContaining({
        locator: expect.objectContaining({ routingHint: "C:/A" }),
      }),
    );
    expect(restored?.sessionId).not.toBe(a?.sessionId);
    expect(workspace.getState().session.presentation.viewMode).toBe("grid");
    await workspace.releaseReadmittableHistorySessions();
    await workspace.forward();
    expect(workspace.getState().browse?.location.displayName).toBe("C:/B");
    await workspace.dispose();
  });

  it("bounds re-admissible Browse cache while preserving long pane history", async () => {
    let serial = 0, maximum = 0;
    const live = new Set<string>();
    const opened = (path: string) => {
      const sessionId = `bounded-${++serial}`;
      live.add(sessionId); maximum = Math.max(maximum, live.size);
      return { sessionId, rootPathRef: { id: `path-${serial}` }, location: {
        ref: { kind: "ephemeral", browseSessionId: sessionId, locationId: `location-${serial}` },
        displayName: path, kind: "local", availability: "available", freshness: "not_applicable", capabilities: {},
      } };
    };
    const workspace = new FileWorkspaceController({
      browseOpen: async (request: any) => opened(request.routingHint),
      browseRestore: async (request: any) => opened(request.locator.routingHint),
      browseDispose: async ({ sessionId }: any) => { live.delete(sessionId); },
      browseRetainPath: async () => undefined, browseReleasePath: async () => undefined,
    } as unknown as FileWorkspaceApi);
    for (let i = 0; i < 40; i++) await workspace.openBrowse({ platform: "windows", routingHint: `C:/Folder-${i}` });
    for (let i = 0; i < 6; i++) await workspace.back();
    expect(workspace.getState().browse?.location.displayName).toBe("C:/Folder-33");
    expect(workspace.getState().session.history).toHaveLength(40);
    expect(maximum).toBeLessThanOrEqual(2);
    await workspace.dispose();
    expect(live.size).toBe(0);
  });

  it("retains opaque history without a safe restore locator", async () => {
    let serial = 0;
    const dispose = vi.fn(async () => undefined);
    const api = {
      browseOpen: async () => ({
        sessionId: `session-${++serial}`,
        rootPathRef: { id: `root-${serial}` },
        location: {
          ref: {
            kind: "ephemeral",
            browseSessionId: `session-${serial}`,
            locationId: `location-${serial}`,
          },
          displayName: "Opaque",
          capabilities: {},
        },
      }),
      browseDispose: dispose,
      browseRetainPath: async () => undefined,
      browseReleasePath: async () => undefined,
    } as unknown as FileWorkspaceApi;
    const workspace = new FileWorkspaceController(api);
    const opaque = await workspace.openBrowse({
      platform: "windows",
      routingHint: "",
      globalEntryId: "opaque-global-id",
    });
    await workspace.openBrowse({ platform: "windows", routingHint: "C:/B" });
    await workspace.releaseReadmittableHistorySessions();
    expect(dispose).not.toHaveBeenCalledWith({ sessionId: opaque!.sessionId });
    await workspace.dispose();
  });

  it("builds path-bar routing hints without treating them as access grants", () => {
    expect(pathCrumbs("C:\\Team\\Reports", "win32")).toEqual([
      { label: "C:", path: "C:\\" },
      { label: "Team", path: "C:\\Team" },
      { label: "Reports", path: "C:\\Team\\Reports" },
    ]);
    expect(pathCrumbs("/Users/zen", "darwin").at(-1)?.path).toBe("/Users/zen");
  });
});
