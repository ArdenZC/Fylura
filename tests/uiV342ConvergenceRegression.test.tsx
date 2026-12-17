// @vitest-environment happy-dom

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import { syncSegmentGroupPosition } from "../src/components/motion/SegmentedMotion";
import { compactPath, detectBrowserPlatform } from "../src/utils/viewHelpers";
import {
  FileLibraryContextMenu,
  fileLibraryMenuShortcut,
  libraryTransferMenuItems
} from "../src/views/fileLibrary/library/LibraryContextMenu";
import { FileLibraryExperienceController } from "../src/views/fileLibrary/fileLibraryExperience";
import { formatBrowseParentSubtitle } from "../src/views/fileLibrary/list/SharedFileList";
import { WorkbenchLayout } from "../src/views/fileLibrary/workbench/WorkbenchLayout";
import { FileWorkbenchModel, type WorkbenchPane } from "../src/views/fileLibrary/workbench/workbenchModel";
import { isAuthoritativeSafeTrashDirectory } from "../src/views/restore/RestoreView";
import { GeneralSettingsSection } from "../src/views/settings/sections/GeneralSettingsSection";

const zh = makeTranslator("zh");
const en = makeTranslator("en");

describe("v3.42 UI/UX convergence & cross-platform polish regressions", () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    document.body.innerHTML = '<div id="test-root"></div>';
    container = document.getElementById("test-root") as HTMLDivElement;
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    document.body.innerHTML = "";
    vi.restoreAllMocks();
  });

  it("adapts context-menu keyboard shortcuts between macOS Command symbols and Windows Ctrl keys", () => {
    expect(fileLibraryMenuShortcut("copy", "darwin")).toBe("⌘C");
    const originalPlatform = Object.getOwnPropertyDescriptor(navigator, "platform");
    Object.defineProperty(navigator, "platform", { get: () => "MacIntel", configurable: true });
    try {
      expect(detectBrowserPlatform()).toBe("darwin");
    } finally {
      if (originalPlatform) Object.defineProperty(navigator, "platform", originalPlatform);
    }
    expect(fileLibraryMenuShortcut("cut", "darwin")).toBe("⌘X");
    expect(fileLibraryMenuShortcut("paste", "darwin")).toBe("⌘V");
    expect(fileLibraryMenuShortcut("safe_delete", "darwin")).toBe("⌘⌫");
    expect(fileLibraryMenuShortcut("new_folder", "darwin")).toBe("⇧⌘N");
    expect(fileLibraryMenuShortcut("refresh", "darwin")).toBe("⌘R");

    expect(fileLibraryMenuShortcut("copy", "win32")).toBe("Ctrl+C");
    expect(fileLibraryMenuShortcut("cut", "win32")).toBe("Ctrl+X");
    expect(fileLibraryMenuShortcut("paste", "win32")).toBe("Ctrl+V");
    expect(fileLibraryMenuShortcut("safe_delete", "win32")).toBe("Del");
    expect(fileLibraryMenuShortcut("new_folder", "win32")).toBe("Ctrl+Shift+N");
    expect(fileLibraryMenuShortcut("refresh", "win32")).toBe("F5");

    const macTransfer = libraryTransferMenuItems({
      t: en,
      platform: "darwin",
      closeContextMenu: () => undefined,
      requestAction: () => undefined
    });
    expect(macTransfer.map((item) => item.shortcut)).toEqual(["⌘C", "⌘X", "⌘V", undefined]);

    const winTransfer = libraryTransferMenuItems({
      t: zh,
      platform: "win32",
      closeContextMenu: () => undefined,
      requestAction: () => undefined
    });
    expect(winTransfer.map((item) => item.shortcut)).toEqual(["Ctrl+C", "Ctrl+X", "Ctrl+V", undefined]);
  });

  it("renders context-menu shortcuts via data-shortcut without polluting accessible labels", async () => {
    await act(async () => {
      root.render(
        createElement(FileLibraryContextMenu, {
          x: 40,
          y: 40,
          title: "report.pdf",
          ariaLabel: "Actions",
          onClose: () => undefined,
          items: [
            { label: "复制", shortcut: fileLibraryMenuShortcut("copy", "darwin"), action: () => undefined },
            { label: "移入系统回收站", danger: true, dividerBefore: true, action: () => undefined }
          ]
        })
      );
    });

    const menuItems = [...document.body.querySelectorAll<HTMLButtonElement>("[role='menuitem']")];
    expect(menuItems).toHaveLength(2);
    expect(menuItems[0]?.getAttribute("aria-label")).toBe("复制");
    expect(menuItems[0]?.getAttribute("data-shortcut")).toBe("⌘C");
    expect(menuItems[0]?.querySelector("kbd[aria-hidden='true']")?.textContent).toBe("⌘C");
    expect(menuItems[1]?.getAttribute("data-danger")).toBe("true");
    expect(document.body.querySelectorAll("[role='separator']")).toHaveLength(1);
  });

  it("never misclassifies extensionless files or dotfiles as directories in Safe Trash", () => {
    // Extensionless ordinary files and dotfiles without authoritative isDir must stay file icons (false)
    for (const fileName of ["Makefile", "Dockerfile", "LICENSE", "README", "cache", "temp", ".env", ".gitignore", ".DS_Store"]) {
      expect(
        isAuthoritativeSafeTrashDirectory({
          kind: "cleanup",
          item: { isDir: undefined },
          preview: { isDir: undefined }
        }),
        `cleanup item ${fileName} without isDir authority`
      ).toBe(false);

      expect(
        isAuthoritativeSafeTrashDirectory({
          kind: "cleanup",
          item: { isDir: false },
          preview: { isDir: false }
        }),
        `cleanup item ${fileName} explicitly non-directory`
      ).toBe(false);

      expect(
        isAuthoritativeSafeTrashDirectory({
          kind: "op",
          log: { operation_type: "move_to_trash" }
        }),
        `move_to_trash log for ${fileName}`
      ).toBe(false);
    }

    // Explicit directory authority renders as directory (true)
    expect(
      isAuthoritativeSafeTrashDirectory({
        kind: "cleanup",
        item: { isDir: true }
      })
    ).toBe(true);
    expect(
      isAuthoritativeSafeTrashDirectory({
        kind: "cleanup",
        item: { isDir: undefined },
        preview: { isDir: true }
      })
    ).toBe(true);
    expect(
      isAuthoritativeSafeTrashDirectory({
        kind: "op",
        log: { operation_type: "create_directory" }
      })
    ).toBe(true);
  });

  it("middle-truncates long Windows and macOS paths on separator boundaries while preserving leaf names", () => {
    const winLong = compactPath("C:/Users/Zen/Projects/fylura-flagship-2026/packages/desktop/cache", 42);
    expect(winLong).toContain("C:\\");
    expect(winLong).toContain("...");
    expect(winLong.endsWith("\\cache")).toBe(true);

    const macLong = compactPath("/Users/zen/Documents/University/2026-Autumn/Archive/lecture-notes.pdf", 44);
    expect(macLong.startsWith("/Users/")).toBe(true);
    expect(macLong).toContain("...");
    expect(macLong.endsWith("/lecture-notes.pdf")).toBe(true);
  });

  it("positions segmented sliding-pill CSS variables without initial mount jump and animates on tab switch", () => {
    const group = document.createElement("div");
    group.className = "zc-seg";
    const btnA = document.createElement("button");
    btnA.setAttribute("aria-pressed", "true");
    Object.defineProperty(btnA, "offsetLeft", { value: 3, configurable: true });
    Object.defineProperty(btnA, "offsetTop", { value: 3, configurable: true });
    Object.defineProperty(btnA, "offsetWidth", { value: 78, configurable: true });
    Object.defineProperty(btnA, "offsetHeight", { value: 27, configurable: true });

    const btnB = document.createElement("button");
    btnB.setAttribute("aria-pressed", "false");
    Object.defineProperty(btnB, "offsetLeft", { value: 83, configurable: true });
    Object.defineProperty(btnB, "offsetTop", { value: 3, configurable: true });
    Object.defineProperty(btnB, "offsetWidth", { value: 92, configurable: true });
    Object.defineProperty(btnB, "offsetHeight", { value: 27, configurable: true });

    group.append(btnA, btnB);
    container.appendChild(group);

    syncSegmentGroupPosition(group, false);
    expect(group.getAttribute("data-zc-seg-ready")).toBe("true");
    expect(group.getAttribute("data-zc-seg-animate")).toBeNull();
    expect(group.style.getPropertyValue("--zc-seg-x")).toBe("3px");
    expect(group.style.getPropertyValue("--zc-seg-w")).toBe("78px");

    btnA.setAttribute("aria-pressed", "false");
    btnB.setAttribute("aria-pressed", "true");
    syncSegmentGroupPosition(group, true);
    expect(group.getAttribute("data-zc-seg-animate")).toBe("true");
    expect(group.style.getPropertyValue("--zc-seg-x")).toBe("83px");
    expect(group.style.getPropertyValue("--zc-seg-w")).toBe("92px");
  });

  it("resets multi-pane split proportions to 50/50 on divider double-click", async () => {
    const model = new FileWorkbenchModel(new FileLibraryExperienceController());
    const initialTab = model.getSnapshot().tabs[0]!;
    model.setPaneCount(initialTab.id, 2);
    model.setSizes(initialTab.id, "columnSizes", [1.44, 0.56, 1, 1]);

    const renderLayout = async () => {
      const tab = model.getSnapshot().tabs[0]!;
      await act(async () => {
        root.render(
          createElement(WorkbenchLayout, {
            tab,
            model,
            wide: true,
            revealCount: 2,
            label: "Resize pane",
            disabled: false,
            children: tab.panes.map((pane: WorkbenchPane) => createElement("div", { key: pane.id }, pane.id))
          })
        );
      });
    };

    await renderLayout();
    const separator = container.querySelector<HTMLElement>("[role='separator']");
    expect(separator?.getAttribute("aria-valuenow")).toBe("72");

    await act(async () => {
      separator?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    });
    const resetTab = model.getSnapshot().tabs[0]!;
    expect(resetTab.columnSizes.slice(0, 2)).toEqual([1, 1]);
  });

  it("renders GeneralSettingsSection with accurate workspace subtitle and separated shortcut keycaps", () => {
    const html = renderToStaticMarkup(
      createElement(GeneralSettingsSection, {
        t: zh,
        closeBehavior: "ask",
        onCloseBehavior: () => undefined,
        backgroundIndexOnStartup: true,
        onBackgroundIndexOnStartup: () => undefined,
        launchAtLogin: false,
        onLaunchAtLogin: () => undefined,
        language: "zh",
        onLanguage: () => undefined,
        theme: "dark",
        onTheme: () => undefined,
        density: "default",
        onDensity: () => undefined,
        aiSettings: { enabled: false, provider: "ollama" },
        onOpenAISettings: () => undefined,
        folderNamingLanguage: "zh",
        onFolderNamingLanguage: () => undefined,
        searchHotkeyLabel: "Ctrl + K",
        folderFilterHotkeyLabel: "Ctrl + F",
        onOpenSearchSettings: () => undefined
      })
    );

    expect(html).toContain(zh("settingsFilesWorkspaceDesc"));
    expect(html).not.toContain(zh("settingsScanRootsDesc"));
    expect(html).toContain(zh("changeHotkey"));
  });

  it("preserves v3.40 ambient glass shell, flush Files/Settings panels, and resting hidden checkboxes", () => {
    const flagshipCss = readFileSync(resolve("src/styles/v342-flagship.css"), "utf8");
    const browseCss = readFileSync(resolve("src/views/fileLibrary/browse/browseMode.css"), "utf8");
    const appShell = readFileSync(resolve("src/components/AppShell.tsx"), "utf8");

    // 5-layer ambient stage & 38% translucent sidebar glass must not be painted opaque
    expect(flagshipCss).toContain("rgba(42, 149, 254, 0.62)");
    expect(flagshipCss).toContain("rgba(122, 92, 255, 0.34)");
    expect(flagshipCss).toContain("rgba(32, 196, 222, 0.30)");
    expect(flagshipCss).toContain("--zc-glass-sidebar: rgba(255, 255, 255, 0.38)");
    expect(flagshipCss).not.toContain("background-color: #f4f7fb !important");
    expect(flagshipCss).not.toContain("background-color: #fcfdff !important");

    // Wide desktop windows keep main sidebar expanded by default (narrow windows still auto-rail)
    expect(appShell).not.toContain("const autoRail =");

    // Files table & Settings nav must stay flush inside workspace without nested card frames
    expect(flagshipCss).toContain("margin: 0 !important;");
    expect(flagshipCss).not.toContain("margin: 10px 12px !important;");
    expect(flagshipCss).not.toContain("[data-settings-v340] [data-settings-section-nav-shell]");

    // Breadcrumbs must left-align block text so ellipsis never center-clips both ends
    expect(browseCss).toMatch(/\.browse-breadcrumb\s*\{[\s\S]*?display:\s*block;[\s\S]*?text-align:\s*left;/);

    // Unselected row checkboxes stay hidden at rest (opacity: 0)
    expect(flagshipCss).toMatch(
      /\.shared-file-list-shell\[data-multi-select="false"\]\s+\.shared-file-list-row\s+\.shared-file-list-checkbox\s*\{\s*opacity:\s*0;/
    );
  });

  it("formats browse row parent subtitles into clean relative folder breadcrumbs", () => {
    expect(formatBrowseParentSubtitle("C:/U3/Finder/Documents/Workspace")).toBe("Documents / Workspace");
    expect(formatBrowseParentSubtitle("C:\\Users\\Zen\\Documents\\Workspace")).toBe("Documents / Workspace");
    expect(formatBrowseParentSubtitle("/Users/zen/Documents/Brand")).toBe("Documents / Brand");
    expect(formatBrowseParentSubtitle(undefined)).toBeUndefined();
  });

  it("keeps all 16–256px Windows taskbar/desktop ICO and macOS ICNS icon frames orientation-aligned with build/icon.png", () => {
    const output = execFileSync(process.execPath, [resolve("scripts/verifyFyluraIcons.mjs")], {
      encoding: "utf8"
    });
    expect(output).toContain("orientation parity, and native small frames: PASS");
  });
});
