// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useOpenRecentFile } from "../src/hooks/useOpenRecentFile";
import { loadRecentFiles } from "../src/store/recentFiles";
import { useFileLibraryInspectorStore, useFileLibrarySelectionStore } from "../src/store/useFileLibraryV2Store";

const api = vi.hoisted(() => ({
  lookup: vi.fn(), query: vi.fn(), browse: vi.fn(), error: vi.fn(), setView: vi.fn(),
  session: { requestEpoch: 1, isEpochCurrent(epoch: number) { return epoch === this.requestEpoch; } }
}));
vi.mock("../src/api/tauriApi", () => ({
  tauriApi: { getFileLibraryDetail: api.lookup, queryFileLibraryV2: api.query }
}));
vi.mock("../src/contexts/AppContexts", () => ({
  useCommandContext: () => ({ platform: "win32" }),
  useI18nContext: () => ({ t: (key: string) => key }),
  useNavigationContext: () => ({ setView: api.setView, onError: api.error })
}));
vi.mock("../src/views/fileLibrary/FileLibraryExperienceProvider", () => ({
  useOptionalFileLibraryExperience: () => ({ controller: {
    workspace: { session: api.session, getState: () => ({ suspended: false }) }, openBrowse: api.browse
  } })
}));

async function openRecent(file: { id: string }) {
  const root = createRoot(document.createElement("div"));
  let open!: ReturnType<typeof useOpenRecentFile>;
  function MountedAction() {
    open = useOpenRecentFile();
    return null;
  }
  try {
    await act(async () => root.render(<MountedAction />));
    await act(async () => open(file));
  } finally {
    await act(async () => root.unmount());
  }
}

describe("recent managed files", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    api.session.requestEpoch = 1;
    useFileLibrarySelectionStore.getState().clear();
  });

  it("projects only live files in backend order and resolves a fresh parent from the accepted id", async () => {
    const files = Array.from({ length: 12 }, (_, index) => ({
      id: String(index), name: "report.txt", displayDirectory: "C:/old", modifiedAt: 10,
      isDirectory: index === 0, isStale: index === 1
    }));
    api.query.mockResolvedValueOnce({ files, hasMore: true, nextCursor: "unused" });
    const recent = await loadRecentFiles();
    expect(api.query).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
      pageSize: 12, cursor: null, query: expect.objectContaining({
        sort: { kind: "modified", direction: "desc" }, scope: { kind: "all_enabled_roots" }
      })
    }));
    expect(recent.map((item) => item.id)).toEqual(["2", "3", "4", "5", "6"]);
    api.lookup.mockResolvedValueOnce({ id: "2", path: "D:/资料/report.txt", isStale: false })
      .mockResolvedValueOnce({ id: "2", path: "D:/资料/report.txt", name: "admitted.txt" });
    api.browse.mockResolvedValueOnce({});
    await openRecent(recent[0]);
    expect(api.lookup.mock.calls).toEqual([["2"], ["2"]]);
    expect(api.lookup.mock.invocationCallOrder[0]).toBeLessThan(api.browse.mock.invocationCallOrder[0]);
    expect(api.lookup.mock.invocationCallOrder[1]).toBeGreaterThan(api.browse.mock.invocationCallOrder[0]);
    expect(useFileLibraryInspectorStore.getState().detail?.name).toBe("admitted.txt");
    expect(api.browse).toHaveBeenCalledExactlyOnceWith({ platform: "windows", routingHint: "D:/资料" });
    expect(useFileLibrarySelectionStore.getState().focusedId).toBe("2");
  });

  it.each([{ id: "other", isStale: false }, { id: "2", isStale: true }])("rejects stale or replaced detail %#", async (detail) => {
    api.lookup.mockResolvedValueOnce({ ...detail, path: "C:/old/report.txt" });
    await openRecent({ id: "2" });
    expect(api.browse).not.toHaveBeenCalled();
    expect(api.error).toHaveBeenCalledWith("wbNavigationFailed");
    expect(useFileLibrarySelectionStore.getState()).toMatchObject({ focusedId: "", selection: null });
  });

  it("discards a delayed lookup after a new workspace navigation", async () => {
    api.lookup.mockImplementationOnce(async () => {
      api.session.requestEpoch += 1;
      return { id: "2", path: "D:/资料/report.txt", isStale: false };
    });
    await openRecent({ id: "2" });
    expect(api.browse).not.toHaveBeenCalled();
    expect(api.error).not.toHaveBeenCalled();
    expect(useFileLibrarySelectionStore.getState()).toMatchObject({ focusedId: "", selection: null });
  });
});
