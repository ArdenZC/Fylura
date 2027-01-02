// @vitest-environment happy-dom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { WorkspaceSession } from "../src/fileWorkspace/workspaceSession";
import { makeTranslator } from "../src/i18n";
import { layoutForWidth, treeLayout, workspaceLayoutWidth, WorkspaceCommandBar } from "../src/views/fileLibrary/FileLibraryWorkspace";
import { FileLibraryContextMenu } from "../src/views/fileLibrary/library/LibraryContextMenu";
import {
  isFileLibraryFocusTarget,
  isFileLibraryShortcutExcludedTarget
} from "../src/views/fileLibrary/fileLibraryInteraction";

const t = makeTranslator("en");
const read = (file: string) => readFileSync(resolve(process.cwd(), file), "utf8");

describe("W2-10 interaction/accessibility/responsive integration contracts", () => {
  it("lets editing and dialog-owned controls keep Cmd/Ctrl+F", () => {
    const input = document.createElement("input");
    const textarea = document.createElement("textarea");
    const select = document.createElement("select");
    const editable = document.createElement("div");
    editable.contentEditable = "true";
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    const dialogButton = document.createElement("button");
    dialog.append(dialogButton);
    const ordinaryButton = document.createElement("button");

    expect(isFileLibraryShortcutExcludedTarget(input)).toBe(true);
    expect(isFileLibraryShortcutExcludedTarget(textarea)).toBe(true);
    expect(isFileLibraryShortcutExcludedTarget(select)).toBe(true);
    expect(isFileLibraryShortcutExcludedTarget(editable)).toBe(true);
    expect(isFileLibraryShortcutExcludedTarget(dialogButton)).toBe(true);
    expect(isFileLibraryShortcutExcludedTarget(ordinaryButton)).toBe(false);
  });

  it("keeps command-bar target, navigation and context state exposed", () => {
    const html = renderToStaticMarkup(createElement(WorkspaceCommandBar, {
      mode: "browse",
      targetLabel: "Work folder",
      canGoBack: true,
      canGoForward: false,
      onBack: vi.fn(),
      onForward: vi.fn(),
      navigationOpen: false,
      onNavigationToggle: vi.fn(),
      contextOpen: true,
      onContextToggle: vi.fn(),
      t
    }));

    expect(html).toContain('role="toolbar"');
    expect(html).toContain('aria-controls="file-library-navigation-slot"');
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain('aria-expanded="true"');
    expect(html).toContain('aria-label="Work folder"');
    // ADR-0016 removed the Library/Browse tablist; the command bar keeps one
    // presented mode plus pressed-state view and context toggles.
    expect(html).toContain('data-file-library-presented-mode="browse"');
    expect(html).not.toContain('role="tab"');
    expect(html).toContain('aria-pressed="true"');
  });

  it("uses one bounded menu keyboard owner for source context menus", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const root = createRoot(host);
    try {
      await act(async () => root.render(createElement(FileLibraryContextMenu, {
        x: 12,
        y: 18,
        title: "notes.txt",
        ariaLabel: "Browse item menu",
        items: [
          { label: "Open context", action: vi.fn() },
          { label: "Clear selection", action: vi.fn() }
        ],
        onClose: vi.fn()
      })));

      const menu = document.body.querySelector('[role="menu"]');
      expect(menu).not.toBeNull();
      expect(menu?.getAttribute("aria-label")).toBe("Browse item menu");
      expect(menu?.querySelectorAll('[role="menuitem"]').length).toBe(2);
      expect(menu?.textContent).toContain("Open context");
      expect(menu?.textContent).toContain("Clear selection");
    } finally {
      await act(async () => root.unmount());
      host.remove();
    }
  });

  it("keeps focus fallback source-owned and removes delayed local focus chains", () => {
    const list = document.createElement("div");
    list.tabIndex = 0;
    document.body.append(list);
    expect(isFileLibraryFocusTarget(list)).toBe(true);

    const libraryMode = read("src/views/fileLibrary/library/LibraryMode.tsx");
    const contentCompatibility = read("src/views/fileLibrary/library/useLibraryContent.ts");
    expect(libraryMode).not.toContain("previewOpenEpoch.current !== closeEpoch");
    expect(libraryMode).not.toContain("previewOpenEpoch.current === closeEpoch");
    expect(contentCompatibility).not.toContain("requestAnimationFrame");
  });

  it("keeps Browse partial ARIA truthful and wires both item context-menu paths", () => {
    const browseMode = read("src/views/fileLibrary/browse/BrowseMode.tsx");
    const grid = read("src/views/fileLibrary/list/SharedFileGrid.tsx");
    expect(browseMode).toContain("onOpenContextMenu={() => openFocusedContextMenu()}");
    expect(browseMode).toContain("handleRowContextMenu(event, entry)");
    expect(browseMode).toContain('ariaLabel={t("browseContextMenu")}');
    const adapters = read("src/views/fileLibrary/list/interactionAdapters.ts");
    expect(adapters).toContain('rowCountIsExact: !source.hasMore && source.collection?.provenance.completion === "complete"');
    expect(adapters).toContain('source.collection.provenance.knownCount === rowCount');
    expect(grid).toContain('aria-rowcount={interaction.rowCountIsExact ? rowCount : undefined}');
    expect(grid).toContain("aria-colindex={columnIndex + 1}");
  });

  it("keeps compact overlay policy and reduced-motion behavior explicit", () => {
    const workspace = read("src/views/fileLibrary/FileLibraryWorkspace.tsx");
    const workspaceCss = read("src/views/fileLibrary/fileLibraryWorkspace.css");
    const browseCss = read("src/views/fileLibrary/browse/browseMode.css");
    // v3.40 keeps one overlay owner per presentation: opening the drawer closes
    // the inspector, and opening the inspector closes the drawer below `large`.
    expect(workspace).toContain("if (nextOpen && contextOpen) controller.setContextOpen(false)");
    expect(workspace).toContain('if (nextOpen && layout !== "large") setNavigationOpen(false)');
    // The inline tree and the drawer keep separate state so a resize never
    // silently opens an overlay.
    expect(workspace).toContain('const treeInline = dockTree && treeOpen');
    expect(workspace).toContain('const navigationVisible = dockTree ? treeOpen : navigationOpen');
    expect(workspaceCss).toContain("@media (prefers-reduced-motion: reduce)");
    expect(browseCss).toContain("@media (prefers-reduced-motion: reduce)");
  });

  it("keeps the same layout and column limits when redundant width updates are skipped", () => {
    for (const width of [0, 420, 699, 700, 730, 819, 820, 883, 884, 930, 1119, 1120, 1580, 3840]) {
      const effective = workspaceLayoutWidth(width);
      expect(layoutForWidth(effective)).toBe(layoutForWidth(width));
      const actual = treeLayout(width, 340);
      const result = treeLayout(effective, 340);
      expect(result.dockTree).toBe(actual.dockTree);
      expect(result.visibleTreeWidth).toBe(actual.visibleTreeWidth);
      if (actual.dockTree) expect(result.maxTreeWidth).toBe(actual.maxTreeWidth);
    }
    expect(workspaceLayoutWidth(1600)).toBe(workspaceLayoutWidth(1120));
    expect(workspaceLayoutWidth(900)).toBe(workspaceLayoutWidth(1100));
  });

  it("reserves space for files without hiding navigation behind the wide inspector breakpoint", () => {
    expect(treeLayout(1038, 340)).toMatchObject({ dockTree: true, visibleTreeWidth: 340 });
    expect(treeLayout(820, 340)).toMatchObject({ dockTree: true, visibleTreeWidth: 276 });
    expect(treeLayout(700, 340)).toMatchObject({ dockTree: true, visibleTreeWidth: 156 });
    expect(treeLayout(699, 156).dockTree).toBe(false);
    expect(treeLayout(1200, 156, true).dockTree).toBe(false);
  });

  it("keeps the locations column independently resizable, collapsible and re-openable", () => {
    const workspace = read("src/views/fileLibrary/FileLibraryWorkspace.tsx");
    const filesChrome = read("src/views/fileLibrary/fileLibraryV340.css");

    // Width is a persisted preference clamped to a usable range, so the column
    // never collapses below a readable name or eats the list.
    expect(workspace).toContain("export function clampTreeWidth");
    expect(workspace).toContain("TREE_WIDTH_MIN = 156");
    expect(workspace).toContain("TREE_WIDTH_MAX = 340");
    expect(workspace).toContain("LIBRARY_TREE_WIDTH_KEY");
    expect(workspace).toContain("--file-tree-width");
    // The resizer is a focusable separator with pointer capture, keyboard steps
    // and a double-click reset.
    expect(workspace).toContain('role="separator"');
    expect(workspace).toContain('aria-orientation="vertical"');
    expect(workspace).toContain("setPointerCapture");
    expect(workspace).toContain("onDoubleClick={() => onCommit(TREE_WIDTH_DEFAULT)}");
    // Dragging only previews; the release commits so a drag does not spam
    // localStorage on every pointer move.
    expect(workspace).toContain("onPreview=");
    expect(workspace).toContain("onCommit=");
    expect(workspace).toContain('event.key === "ArrowLeft"');
    // Collapsed state keeps an edge affordance instead of a permanent 0px row.
    expect(workspace).toContain("file-library-tree-handle");
    expect(filesChrome).toContain(".file-library-tree-resizer");
    expect(filesChrome).toContain("cursor: col-resize");
    expect(filesChrome).toContain(".file-library-tree-handle");
  });

  it("restores Browse query presentation through WorkspaceSession Back/Forward", () => {
    const browseTarget = {
      kind: "browse" as const,
      location: { kind: "ephemeral" as const, browseSessionId: "session-w210", locationId: "location-w210" },
      pathRef: { id: "root-w210" }
    };
    const libraryTarget = { kind: "library" as const, source: "custom" as const, key: "library-w210" };
    const query = { text: "notes", entryKind: "file" as const };
    const session = new WorkspaceSession({ initialTarget: browseTarget });

    expect(session.setPresentation({ browseQuery: query })).toBe(true);
    expect(session.navigate(libraryTarget)).toBe(true);
    expect(session.getState().presentation.browseQuery).toBeUndefined();
    expect(session.back()).toBe(true);
    expect(session.getState().presentation.browseQuery).toEqual(query);
    expect(session.forward()).toBe(true);
    expect(session.getState().presentation.browseQuery).toBeUndefined();
  });
});
