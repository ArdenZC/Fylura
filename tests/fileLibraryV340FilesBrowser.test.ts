import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { listDivider, fitListWidths, listColumnSet, listNameMinWidth, listRowHeight, loadedSelectionState } from "../src/views/fileLibrary/list/SharedFileList";
import { folderDirectFilesSummary, statusCountText, statusSelectionText } from "../src/views/fileLibrary/status/FileLibraryStatusBar";
import { librarySelectionCount, librarySelectionSize } from "../src/views/fileLibrary/status/libraryStatus";
import { folderDirectFileSize } from "../src/views/fileLibrary/browse/folderSizeSemantics";
import type { PresentationInteractionProjection } from "../src/views/fileLibrary/list/interactionContracts";
import type { LibrarySourceOwner } from "../src/views/fileLibrary/library/librarySourceOwner";
import { gridCellsInRow } from "../src/views/fileLibrary/list/SharedFileGrid";
import { makeTranslator } from "../src/i18n";

const t = makeTranslator("en");

describe("v3.40 Files browser surfaces", () => {
  it("uses the 46/36 row ladder and drops optional columns with their tracks", () => {
    expect(listRowHeight("default")).toBe(46);
    expect(listRowHeight("compact")).toBe(36);
    expect(listRowHeight(undefined)).toBe(46);
    for (const liquid of [false, true]) {
      expect(listRowHeight("default", liquid, true)).toBe(38);
      expect(listRowHeight("compact", liquid, true)).toBe(32);
    }
    expect(listRowHeight("default", true)).toBe(44);

    // v3.40 columns are name / type / modified / size. Type survives while a
    // wide window keeps its Inspector open (≈700px list), then modified gives
    // way before size, and only the name survives at the floor.
    expect(listColumnSet(1200)).toEqual({ showType: true, showModified: true, showSize: true });
    expect(listColumnSet(710)).toEqual({ showType: true, showModified: true, showSize: true });
    expect(listColumnSet(500)).toEqual({ showType: false, showModified: false, showSize: true });
    expect(listColumnSet(400)).toEqual({ showType: false, showModified: false, showSize: true });
    expect(listColumnSet(340)).toEqual({ showType: false, showModified: false, showSize: false });
    // The name floor also adapts so a narrow pane never overflows its tracks.
    expect(listNameMinWidth(1200)).toBe(180);
    expect(listNameMinWidth(500)).toBe(150);
    expect(listNameMinWidth(340)).toBe(120);
  });

  it("never reports a loaded page as the directory total", () => {
    expect(statusCountText({ loadedCount: 40, totalCount: 40, t })).toBe("40 items");
    expect(statusCountText({ loadedCount: 40, totalCount: 1200, t })).toBe("Loaded 40 of 1,200");
    // An unknown total is stated as the loaded count only.
    expect(statusCountText({ loadedCount: 40, totalCount: null, t })).toBe("40 items");
  });

  it("only reports direct folder file bytes for a complete unfiltered directory", () => {
    const complete = {
      complete: true,
      hasMore: false,
      knownCount: 3,
      loadedCount: 3,
      queryText: null,
      entryKind: "all",
      allEntriesVisible: true,
      entries: [
        { entryKind: "file", size: 0 },
        { entryKind: "file", size: 2048 },
        { entryKind: "directory", size: 99_999 }
      ]
    } as const;
    expect(folderDirectFileSize(complete)).toBe(2048);
    expect(folderDirectFileSize({ ...complete, entries: [], knownCount: 0, loadedCount: 0 })).toBe(0);
    expect(folderDirectFileSize({ ...complete, entries: [{ entryKind: "file", size: 0 }], knownCount: 1, loadedCount: 1 })).toBe(0);
    for (const incomplete of [
      { ...complete, complete: false },
      { ...complete, hasMore: true },
      { ...complete, knownCount: null },
      { ...complete, loadedCount: 2 },
      { ...complete, queryText: "report" },
      { ...complete, entryKind: "image" },
      { ...complete, allEntriesVisible: false },
      { ...complete, entries: [{ entryKind: "file", size: null }] },
      { ...complete, entries: [{ entryKind: "file", size: Number.POSITIVE_INFINITY }] },
    ]) expect(folderDirectFileSize(incomplete)).toBeNull();
  });

  it("gives an explicit selection size precedence over the direct-folder total", () => {
    expect(folderDirectFilesSummary(2048, "none", t)).toBe("Folder files 2 KB");
    expect(folderDirectFilesSummary(0, "none", t)).toBe("Folder files 0 B");
    expect(folderDirectFilesSummary(2048, "loaded", t)).toBeNull();
    expect(folderDirectFilesSummary(2048, "directory", t)).toBeNull();
    expect(folderDirectFilesSummary(2048, "all", t)).toBeNull();
  });

  it("separates a loaded-page selection from a whole-query selection", () => {
    expect(statusSelectionText({ selectionCount: 0, selectionScope: "none", selectedSize: null, t })).toBe("No selection");
    expect(statusSelectionText({ selectionCount: 3, selectionScope: "loaded", selectedSize: null, t })).toBe("3 selected");
    expect(statusSelectionText({ selectionCount: 3, selectionScope: "loaded", selectedSize: 2048, t })).toBe("3 selected · 2.0 KB");
    expect(statusSelectionText({ selectionCount: 8426, selectionScope: "directory", selectedSize: null, t })).toBe("8,426 selected in this folder");
    expect(statusSelectionText({ selectionCount: 900, selectionScope: "all", selectedSize: null, t })).toBe("All 900 selected");
    // A whole-query selection whose total is still unpublished is counting,
    // never "nothing selected".
    expect(statusSelectionText({ selectionCount: null, selectionScope: "all", selectedSize: null, t })).toBe("All matches selected · counting");
  });

  it("subtracts exclusions from a whole-query selection and keeps an unknown total unknown", () => {
    const source = (selection: unknown, totalCount: number | null) => ({ selection, totalCount } as unknown as LibrarySourceOwner);
    const exclusions = { kind: "all_matching", query: {}, queryFingerprint: "f", snapshotRevision: 1, excludedFileIds: ["a", "b"] };
    expect(librarySelectionCount(source(exclusions, 100))).toBe(98);
    const authoritative = { ...source(exclusions, 100), selectionSummary: { count: 98 } } as LibrarySourceOwner;
    expect(librarySelectionCount(authoritative)).toBe(98);
    expect(librarySelectionCount(source(exclusions, null))).toBeNull();
    expect(librarySelectionCount(source({ kind: "explicit", fileIds: ["x", "y"] }, 100))).toBe(2);
    expect(librarySelectionCount(source(null, 100))).toBe(0);
  });

  it("asks the source which loaded rows are selected instead of comparing counts", () => {
    const entries = ["a", "b", "c"].map((id) => ({ entryRef: { fileId: id } }));
    const selected = new Set(["a", "c"]);
    const interaction = {
      source: "library",
      loadedRowCount: 3,
      entryAt: (index: number) => entries[index],
      isSelected: (entry: { entryRef: { fileId: string } }) => selected.has(entry.entryRef.fileId)
    } as unknown as PresentationInteractionProjection;

    // A whole-query selection excluded one loaded row: the box must stay mixed.
    expect(loadedSelectionState(interaction)).toEqual({ selected: 2, all: false, some: true });
    selected.add("b");
    expect(loadedSelectionState(interaction)).toEqual({ selected: 3, all: true, some: false });
  });

  it("only sums a selection size when every selected file is loaded and sized", () => {
    const files = [{ id: "a", size: 10 }, { id: "b", size: 20 }, { id: "c", size: 30 }];
    expect(librarySelectionSize(files, { kind: "explicit", fileIds: ["a", "b"] })).toBe(30);
    // One selected file is outside the loaded page.
    expect(librarySelectionSize(files, { kind: "explicit", fileIds: ["a", "z"] })).toBeNull();
    // A whole-query selection has no honest size.
    expect(librarySelectionSize(files, { kind: "all_matching" })).toBeNull();
    expect(librarySelectionSize(files, null)).toBeNull();
    expect(librarySelectionSize([{ id: "a" }], { kind: "explicit", fileIds: ["a"] })).toBeNull();
  });

  it("keeps the row checkbox non-interactive for assistive tech", () => {
    const list = readFileSync(resolve("src/views/fileLibrary/list/SharedFileList.tsx"), "utf8");
    // The option row owns selection; the visual checkbox must not become a
    // nested control inside role="option".
    const toggle = readFileSync(resolve("src/views/fileLibrary/list/FileSelectionToggle.tsx"), "utf8");
    expect(toggle).toContain('className="shared-file-list-select-cell" data-row-select-toggle="true" aria-hidden="true"');
    expect(list).toContain("<FileSelectionToggle selected={selected} />");
    expect(list).toContain('role="option"');
    expect(list).toContain("aria-selected={selected}");
    // The header control states its scope from the source capability.
    expect(list).toContain('interaction.capabilities.selectAll === "all_matching"');
    expect(list).toContain('t("statusSelectAllMatching")');
    expect(list).toContain('t("statusSelectAllLoaded")');
    // Density changes re-measure the virtualiser instead of keeping stale sizes.
    expect(list).toContain("rowVirtualizer.measure()");
  });

  it("bounds each grid row to the entries it actually has", () => {
    // A complete directory must not render ghost tiles after its last entry.
    expect(gridCellsInRow(0, 7, 4)).toBe(4);
    expect(gridCellsInRow(0, 7, 14)).toBe(7);
    expect(gridCellsInRow(1, 7, 10)).toBe(3);
    expect(gridCellsInRow(2, 7, 14)).toBe(0);
    expect(gridCellsInRow(2, 7, 15)).toBe(1);
    expect(gridCellsInRow(0, 7, 0)).toBe(0);
  });

  it("presents Finder columns from the pane's own navigation stack", () => {
    const view = readFileSync(resolve("src/views/fileLibrary/browse/BrowseColumnView.tsx"), "utf8");
    expect(view).toContain("source.breadcrumbs.map");
    expect(view).toContain("cachedColumns.get(crumb.pathRef.id)");
    expect(view).toContain('t("browseColumnLoadHint")');
    // Selection and pagination still go through the pane's projection; the
    // view never enumerates on its own.
    expect(view).toContain("interaction.actions.select");
    expect(view).toContain("interaction.actions.loadMore");
    expect(view).toContain("interaction.hasMore");
    // Hidden files follow the same display rule as list and grid.
    expect(view).toContain("showHidden ? cached : cached.filter((entry) => !entry.isHidden)");
    // Ancestor activation carries its own column so the chain cannot be
    // appended to the current directory.
    expect(view).toContain("onActivate(entry, isCurrent ? null : crumb)");
    // No second session or enumeration is created here.
    expect(view).not.toContain("browseStartEnumeration");
    expect(view).not.toContain("locationBrowse");
  });

  it("accepts the columns view mode in persisted presentation state", () => {
    const session = readFileSync(resolve("src/fileWorkspace/workspaceSession.ts"), "utf8");
    expect(session).toContain('export type WorkspaceViewMode = "list" | "grid" | "columns";');
    expect(session).toContain('const WORKSPACE_VIEW_MODES = ["list", "grid", "columns"] as const;');
    const experience = readFileSync(resolve("src/views/fileLibrary/fileLibraryExperience.ts"), "utf8");
    expect(experience).toContain('viewMode !== "columns"');
  });
});

it("fits visible metadata without overwriting wide-window preferences", () => {
  const preferred = [290, 310, 150, 104];
  const narrow = fitListWidths(preferred, [1, 2, 3], 530, 180);
  expect(narrow[0]).toBeGreaterThanOrEqual(180);
  expect(narrow.reduce((a, b) => a + b, 0)).toBe(530);
  expect(fitListWidths(preferred, [3], 320, 150)).toEqual([216, 310, 150, 104]);
  expect(fitListWidths(preferred, [1, 2, 3], 900, 180)).toEqual([336, 310, 150, 104]);
});

describe("column divider motion", () => {
  const widths = [400, 110, 150, 104];
  it("continues through the adjacent minimum and clamps only at the combined limit", () => {
    const divider = listDivider(widths, [0, 1, 2, 3], 0, 180);
    expect(divider.move(72)).toEqual([472, 68, 120, 104]);
    expect(divider.move(400)).toEqual([532, 68, 100, 64]);
    expect(divider.move(0)).toBe(widths);
  });
  it("moves only visible tracks and preserves the row width", () => {
    expect(listDivider(widths, [0, 2, 3], 2, 150).move(-90)).toEqual([360, 110, 100, 194]);
    expect(listDivider(widths, [0, 1, 2, 3], 1, 180).move(16)).toEqual([400, 126, 134, 104]);
  });
});
