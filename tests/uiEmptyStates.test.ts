import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { makeTranslator } from "../src/i18n";

function read(relativePath: string) {
  return readFileSync(resolve(relativePath), "utf8");
}

describe("ui empty and command states", () => {
  it("uses dedicated command search messages instead of operation copy", () => {
    const commandModal = read("src/components/CommandModal.tsx");
    const t = makeTranslator("zh");

    expect(t("commandNoResults")).toContain("没有找到匹配文件");
    expect(t("commandSearching")).toBe("搜索中…");
    expect(t("commandSearchFailed")).toContain("搜索失败");
    expect(commandModal).toContain('t("commandNoResults")');
    expect(commandModal).toContain('t("commandSearching")');
    expect(commandModal).toContain('t("commandSearchFailed")');
    expect(commandModal).not.toContain('t("noOperations")');
  });

  it("adds combobox/listbox/option aria wiring to command results", () => {
    const commandModal = read("src/components/CommandModal.tsx");

    expect(commandModal).toContain('role="combobox"');
    expect(commandModal).toContain('aria-expanded={showResults}');
    expect(commandModal).toContain('aria-controls="command-results"');
    expect(commandModal).toContain("aria-activedescendant");
    expect(commandModal).toContain('id="command-results"');
    expect(commandModal).toContain('role="listbox"');
    expect(commandModal).toContain('role="option"');
    expect(commandModal).toContain("aria-selected={active}");
    expect(commandModal).toContain("id={`command-result-${index}`}");
  });

  it("shows explicit empty current scan scope guidance in library and hub views", () => {
    const libraryMode = read("src/views/fileLibrary/library/LibraryMode.tsx");
    const organize = read("src/views/organize/OrganizeSuggestionsView.tsx");
    const t = makeTranslator("zh");

    expect(t("noCurrentScanTitle")).toBe("还没有当前扫描目录");
    expect(t("noOrganizeScopeTitle")).toBe("当前没有扫描范围");
    expect(libraryMode).toContain("isEmptyCurrentScanScope");
    expect(libraryMode).toContain('t("noCurrentScanTitle")');
    expect(libraryMode).toContain('t("libraryGoToOverview")');
    expect(libraryMode).toContain('source.setScope({ kind: "all" })');
    expect(organize).toContain('t("organizeNoPlanTitle")');
    expect(organize).toContain('setView("library")');
  });

  it("shows the current library filter next to the library result count", () => {
    const libraryMode = read("src/views/fileLibrary/library/LibraryMode.tsx");
    const t = makeTranslator("zh");

    expect(t("currentLibraryFilter")).toBe("当前筛选");
    expect(t("libraryFilterReview")).toBe("需要确认");
    expect(libraryMode).toContain("activeFilterCount");
    expect(libraryMode).toContain('t("libraryFilterButton")');
  });

  it("frames the file library as a scoped local asset browser", () => {
    const libraryMode = read("src/views/fileLibrary/library/LibraryMode.tsx");
    const list = read("src/views/fileLibrary/list/SharedFileList.tsx");
    const t = makeTranslator("zh");

    expect(t("libraryNoScanTitle")).toBe("还没有索引文件");
    expect(t("libraryNoScopeFilesTitle")).toBe("当前范围没有文件");
    expect(t("libraryNoSearchTitle")).toBe("没有找到匹配文件");
    expect(t("libraryNoFilterTitle")).toBe("当前筛选没有结果");
    expect(libraryMode).toContain("LibraryStatusBar");
    expect(libraryMode).toContain("useFileLibraryLibrarySearchSurface");
    expect(libraryMode).toContain("activeFilterCount");
    expect(libraryMode).toContain("StateBlock");
    expect(libraryMode).toContain("source.totalCount === null ? 0 : Math.max(0, source.totalCount - source.files.length)");
    expect(libraryMode).toContain("Math.min(FILE_LIBRARY_V2_PAGE_SIZE, remainingCount)");
    expect(libraryMode).toContain("FileLibraryFilterPopover");
    expect(libraryMode).toContain("aria-expanded={isFilterOpen}");
    expect(libraryMode).not.toContain("AssetCard");
    expect(libraryMode).toContain("NoticeBanner");
    expect(libraryMode).toContain("library_snapshot_expired");
    expect(libraryMode).not.toContain("ToneBadge");
    expect(libraryMode).not.toContain("emptyState");
    expect(libraryMode).not.toContain("h-[calc(");
    expect(list).toContain("interaction.entryAt(virtualRow.index)");
    expect(list).toContain("aria-activedescendant");
    expect(list).toContain('role="option"');
  });

  it("shows a guided empty preview state with navigation actions", () => {
    const timeline = read("src/views/timeline/TimelineView.tsx");
    const t = makeTranslator("zh");

    expect(t("previewEmptyTitle")).toBe("当前没有可执行整理建议");
    expect(t("goSmartDispatch")).toBe("前往智能整理");
    expect(timeline).toContain('t("previewEmptyTitle")');
    expect(timeline).toContain('t("previewEmptyDesc")');
    expect(timeline).toContain('setView("organize")');
    expect(t("goAutomationWorkspace")).toBe("打开自动化");
    expect(timeline).toContain('setView("automation")');
  });
});
