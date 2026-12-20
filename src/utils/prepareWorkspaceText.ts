import type { Translator } from "../types/ui";

type Label = Parameters<Translator>[0];

// WebView2 reuses shaped runs for identical text at the same size and weight.
// Keep this list limited to static, localized first-screen text. It must never
// depend on a mounted page, filesystem paths or user preferences.
type TextRun = [number, number, ...Label[]];
const sections: TextRun = [11, 500, "navQuickAccess", "navSmartViews", "navColorTags",
  "navThisComputer", "navExternalDevices", "fileLibraryNavigationLocations"];
const headings: TextRun = [14, 600, "browsePlacesTitle", "navThisComputer", "filesCloudProvider", "browseLocationsLibraryTitle"];
const libraryRuns: TextRun[] = [
  [13, 400, "fileLibraryBrowseDetachedDesc"],
  [13, 400, "browseLocationsEmptyDesc"],
  [23, 650, "fileLibraryBrowseDetachedTitle"],
  [12.5, 500, "wbNewFolderTab"],
  [12.5, 400, "navStart"],
  [10.5, 400, "browsePlaceAvailable", "fileLibraryNavigationLocationsEmpty"],
  [16, 700, "browseLocationsEmptyTitle"],
  [11, 500, "navSmartViewsSave", "navManageTags"],
  sections,
  [12, 500, "navStart", "browseChooseFolder", "browseLocationsRetry", "wbPaneLayoutSingle", "browsePlaceDesktop", "browsePlaceDownloads", "browsePlaceDocuments"],
  headings,
  [14, 560, "browsePlaceHome", "browsePlaceDesktop", "browsePlaceDownloads", "browsePlaceDocuments"],
];
const runs: TextRun[] = [
  ...libraryRuns,
  [11.5, 520, "languageDesc"],
  [11.5, 520, "folderNamingDesc"],
  [11.5, 520, "appearanceDesc"],
  [11.5, 520, "densityDesc"],
  [11.5, 520, "closeBehaviorDesc"],
  [11.5, 520, "searchHotkeyDesc"],
  [11.5, 520, "settingsFolderFilterShortcutDesc"],
  [11.5, 520, "quickPreviewSettingDesc"],
  [11.5, 520, "launchAtLoginDesc"],
  [11.5, 520, "settingsAIPrivacyProviderDesc"],
  [11.5, 400, "settingsFilesWorkspaceDesc", "quickPreviewSettingStatus", "hotkeyActiveHint"],
  [11.5, 400, "settingsAIPrivacyCloudOffDesc"],
  [12, 540, "languageChinese", "englishFolderNames", "systemTheme", "askEveryTime", "densityDefault", "settingsAIPrivacyCloudOff"],
  [12, 500, "chineseFolderNames", "lightTheme", "darkTheme", "densityCompact", "minimizeToTray", "quitApp"],
  [16.5, 600, "settingsNavGeneral", "contentSearchAction"],
  [12.5, 540, "settingsNavGeneral"],
  [13, 600, "glassStudio", "glassMore"],
  [12.5, 400, "settingsSearchDesc"],
  [12.5, 400, "settingsNavFiles", "settingsNavAI", "settingsNavStorage", "settingsNavAdvanced"],
  [12.5, 400, "settingsGeneralDesc"],
  [12, 400, "changeHotkey", "settingsConfigure"],
  [13, 540, "wbNewTab", "wbCloseTab", "fmCopy", "fmCut", "fmPaste", "fileLibraryBack", "fileLibraryForward"],
  [13, 540, "language", "folderNaming", "appearance", "density", "closeBehavior"],
  [13, 540, "searchHotkey", "settingsFolderFilterShortcut", "quickPreviewSetting", "launchAtLogin", "settingsAIPrivacyProvider"],
  [11.5, 540, "settingsInterface", "settingsWorkspaceSearch", "settingsFilesWorkspace", "settingsAIPrivacy"]
];

export function prepareWorkspaceText(t: Translator, initialOverview = false) {
  if (!window.requestIdleCallback) return;
  const host = document.createElement("div");
  host.inert = true;
  host.setAttribute("aria-hidden", "true");
  host.style.cssText = "position:fixed;inset:0 auto auto 0;contain:strict;opacity:0;pointer-events:none;white-space:nowrap";
  // WebView2 can pause frame callbacks during startup. Count missed idle
  // opportunities rather than expiring while the window is not rendering.
  let misses = 0;
  let resumeTimer: number | undefined;
  let index = 0;
  let frame = 0;
  let idle = 0;
  function stage(count: number) {
    const batch = runs.slice(index, index + count);
    index += batch.length;
    host.replaceChildren(...batch.map(run => {
      const [size, weight, ...keys] = run;
      const group = document.createElement("div");
      group.style.fontSize = size + "px";
      group.style.fontWeight = String(weight);
      // Shape Settings at the tracking used by its section, group and row labels.
      if (run === headings) group.style.letterSpacing = ".02em";
      if (run === sections) group.style.letterSpacing = ".05em";
      if (size === 16.5 && weight === 600) group.style.letterSpacing = "-.015em";
      if (size === 11.5 && weight === 540) group.style.letterSpacing = ".02em";
      if (size === 13 && weight === 540) group.style.letterSpacing = "-.003em";
      for (const key of keys) {
        const line = document.createElement("div");
        line.textContent = t(key);
        group.append(line);
      }
      return group;
    }));
    if (!host.isConnected) document.body.append(host);
  }
  // During a Settings press, shape the remaining labels before the click.
  // Keep each batch small and leave all actual navigation to the shell.
  function prepareSettings() {
    if (document.hidden || index === runs.length) {
      schedule();
      return;
    }
    stage(3);
    frame = window.requestAnimationFrame(prepareSettings);
  }
  function onNavigationInput(event: Event) {
    if (index < libraryRuns.length || !(event.target instanceof Element)) return;
    const target = event.target.closest<HTMLElement>("[data-nav-target]")?.dataset.navTarget;
    if (target !== "library" && target !== "settings") return;
    if (event instanceof KeyboardEvent && event.key !== "Enter" && event.key !== " ") return;
    if (event instanceof PointerEvent && (!event.isPrimary || event.button !== 0)) return;
    window.cancelIdleCallback(idle);
    window.cancelAnimationFrame(frame);
    window.clearTimeout(resumeTimer);
    if (target === "settings") frame = window.requestAnimationFrame(prepareSettings);
    // Idle callbacks still add layout work to the first library frame.
    else resumeTimer = window.setTimeout(schedule, 200);
  }
  function releaseInput() {
    window.clearTimeout(resumeTimer);
    document.removeEventListener("pointerdown", onNavigationInput, true);
    document.removeEventListener("keydown", onNavigationInput, true);
  }
  function schedule() {
    idle = window.requestIdleCallback(prepare);
  }
  function prepare(deadline: IdleDeadline) {
    if (index === runs.length || misses >= 12) {
      releaseInput();
      host.remove();
      return;
    }
    if (document.hidden) {
      host.remove();
      releaseInput();
      document.addEventListener("visibilitychange", start, { once: true });
      return;
    }
    const budget = deadline.timeRemaining();
    if (budget >= 3) {
      // Bound the amount of layout scheduled for the next frame even when
      // Chromium grants a long idle period. Never force a geometry read.
      const count = budget >= 8 ? 3 : budget >= 6 ? 2 : 1;
      stage(count);
    } else {
      misses++;
    }
    frame = window.requestAnimationFrame(schedule);
  }
  function start() {
    document.addEventListener("pointerdown", onNavigationInput, true);
    document.addEventListener("keydown", onNavigationInput, true);
    schedule();
  }
  if (initialOverview && !document.hidden) stage(libraryRuns.length);
  start();
  return () => {
    releaseInput();
    document.removeEventListener("visibilitychange", start);
    window.cancelIdleCallback(idle);
    window.cancelAnimationFrame(frame);
    host.remove();
  };
}
