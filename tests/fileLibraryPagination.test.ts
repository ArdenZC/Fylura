import { canonicalStore } from "./paginationStoreFixture";
import { describe, expect, it, vi } from "vitest";
import { findLibraryPaginationArchitectureViolations } from "../scripts/performanceArchitectureGuard.mjs";
import { createFileLibraryProjection } from "../src/store/useFileLibraryV2Store";

const query = vi.hoisted(() => vi.fn());
vi.mock("../src/api/tauriApi", () => ({ tauriApi: { queryFileLibraryV2: query } }));

function page(id: string, nextCursor: string | null) {
  return {
    files: [{ id }], nextCursor, hasMore: Boolean(nextCursor), resultState: "ready",
    queryFingerprint: "scope", snapshotRevision: 12, totalCount: 2, countState: "exact"
  };
}

describe("managed pane pagination", () => {
  it("requests only one bounded backend page at a time and forwards the exact cursor", async () => {
    const { useFileLibraryResultStore: result } = createFileLibraryProjection();
    query.mockReset().mockResolvedValueOnce(page("a", "opaque")).mockResolvedValueOnce(page("b", null));
    await result.getState().loadFirstPage();
    await Promise.all([result.getState().loadNextPage(), result.getState().loadNextPage()]);
    await result.getState().loadNextPage();
    expect(query.mock.calls.map(([r]) => [r.pageSize, r.cursor])).toEqual([[50, null], [50, "opaque"]]);
    expect(result.getState().files.map((f) => f.id)).toEqual(["a", "b"]);
  });

  it.each([
    page("a", "advanced"), page("b", "opaque"), { ...page("b", "next"), files: [] },
    { ...page("b", null), snapshotRevision: 13 }, { ...page("b", null), queryFingerprint: "another" },
    { ...page("b", null), files: Array.from({ length: 51 }, (_, i) => ({ id: String(i) })) }
  ])("stops a repeated, unbounded or mixed-snapshot page %#", async (invalid) => {
    const { useFileLibraryResultStore: result } = createFileLibraryProjection();
    query.mockReset().mockResolvedValueOnce(page("a", "opaque")).mockResolvedValueOnce(invalid);
    await result.getState().loadFirstPage();
    await result.getState().loadNextPage();
    await result.getState().loadNextPage();
    expect(query).toHaveBeenCalledTimes(2);
    expect(result.getState()).toMatchObject({ files: [{ id: "a" }], hasMore: false, nextCursor: null, resultState: "snapshot_expired" });
  });

  it("ignores an invalidated response", async () => {
    const { useFileLibraryResultStore: result } = createFileLibraryProjection();
    query.mockReset().mockResolvedValueOnce(page("a", "opaque")).mockResolvedValueOnce(page("b", null));
    await result.getState().loadFirstPage();
    const pending = result.getState().loadNextPage();
    result.getState().clear();
    await pending;
    expect(result.getState().files).toEqual([]);
  });
});

// checkPerformanceArchitecture reads the live modules. Keep mutations local
// and small so the negative cases test the wiring independently of view size.
const shared = (kind: string) => [
  "function SharedFile" + kind + "() {",
  "useVirtualizer({}); decide" + kind + "LoadMore({});",
  "if (!hasMore || isLoadingMore || loadedRowCount === 0) return;",
  "if (loadMoreInFlightRef.current) return; interaction.actions.loadMore(); }"
].join("\n");
const sources = {
  mode: [
    'import { FILE_LIBRARY_V2_PAGE_SIZE } from "../../../store/useFileLibraryV2Store";',
    "function LibraryMode() { const source = useLibrarySourceOwner({});",
    "const interaction = useMemo(() => createLibraryInteractionProjection(source), [source]);",
    "return <><SharedFileGrid interaction={interaction} label={Math.min(FILE_LIBRARY_V2_PAGE_SIZE, remainingCount)} />",
    "<SharedFileList interaction={interaction} label={Math.min(FILE_LIBRARY_V2_PAGE_SIZE, remainingCount)} /></>; }"
  ].join("\n"),
  owner: [
    "function useLibrarySourceOwner() { const projection = usePaneProjection();",
    "const { useFileLibraryResultStore } = projection;",
    ...["files", "loadNextPage", "loadFirstPage", "hasMore", "isLoading"].map((name) =>
      "const " + name + " = useFileLibraryResultStore((state) => state." + name + ");"),
    "useLibraryQueryController({ loadFirstPage, }); return { files, loadNextPage, }; }"
  ].join("\n"),
  controller: 'import { useEffect } from "react"; function useLibraryQueryController({loadFirstPage}) { useEffect(() => { void loadFirstPage(); }, [loadFirstPage]); }',
  interaction: "function createLibraryInteractionProjection(source) { return { actions: { loadMore: source.loadNextPage } }; }",
  list: shared("List"), grid: shared("Grid"),
  storeSource: canonicalStore
};
describe("mounted pagination architecture", () => {
  it("accepts a pane wired to the bounded store", () => {
    expect(findLibraryPaginationArchitectureViolations(sources)).toEqual([]);
  });
  it.each([
    ["owner", "state.files", "state.localFiles"],
    ["controller", "void loadFirstPage()", "void localFirstPage()"],
    ["interaction", "loadMore: source.loadNextPage", "loadMore: source.loadAll"],
    ["mode", "useLibrarySourceOwner({", "tauriApi.queryFileLibraryV2({"],
    ["grid", "loadMoreInFlightRef.current) return", "false) return"],
    ["list", "useVirtualizer(", "fetchAll("],
    ["storeSource", "FILE_LIBRARY_V2_PAGE_SIZE = 50", "FILE_LIBRARY_V2_PAGE_SIZE = 500"]
  ] as const)("rejects a disconnected or unbounded %s", (name, before, after) => {
    const changed = sources[name].replace(before, after);
    expect(changed).not.toBe(sources[name]);
    expect(findLibraryPaginationArchitectureViolations({ ...sources, [name]: changed })).not.toEqual([]);
  });
});
