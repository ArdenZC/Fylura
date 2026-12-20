import type { Translator } from "../types/ui";

type Label = Parameters<Translator>[0];

// WebView2 reuses shaped runs for identical text at the same size and weight.
// Keep this list limited to static, localized first-screen text. It must never
// depend on a mounted page, filesystem paths or user preferences.
type TextRun = [number, number, ...Label[]];
const sections: TextRun = [11, 500, "navQuickAccess", "navSmartViews", "navColorTags",
  "navThisComputer", "navExternalDevices", "fileLibraryNavigationLocations"];
const headings: TextRun = [14, 600, "browsePlacesTitle", "navThisComputer", "filesCloudProvider", "browseLocationsLibraryTitle"];
const runs: TextRun[] = [
  [13, 400, "fileLibraryBrowseDetachedDesc"],
  [13, 400, "browseLocationsEmptyDesc"],
  [23, 650, "fileLibraryBrowseDetachedTitle"],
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
  [11.5, 400, "settingsFilesWorkspaceDesc"],
  [11.5, 400, "settingsAIPrivacyCloudOffDesc"],
  [12, 540, "languageChinese", "englishFolderNames", "systemTheme", "askEveryTime"],
  [12, 500, "chineseFolderNames", "lightTheme", "darkTheme", "minimizeToTray", "quitApp"],
  [16.5, 600, "settingsNavGeneral", "contentSearchAction"],
  [12.5, 540, "settingsNavGeneral"],
  [11, 400, "glassNote"],
  [12.5, 400, "settingsSearchDesc"],
  [12.5, 400, "settingsNavFiles", "settingsNavAI", "settingsNavStorage", "settingsNavAdvanced"],
  [12.5, 400, "settingsGeneralDesc"],
  [13, 540, "language", "folderNaming", "appearance", "density", "closeBehavior"],
  [13, 540, "searchHotkey", "settingsFolderFilterShortcut", "quickPreviewSetting", "launchAtLogin"],
  [11.5, 540, "settingsInterface", "settingsWorkspaceSearch", "settingsFilesWorkspace", "settingsAIPrivacy"],
  [12.5, 500, "wbNewFolderTab"],
  [12.5, 400, "navStart"],
  [10.5, 400, "browsePlaceAvailable", "fileLibraryNavigationLocationsEmpty"],
  [16, 700, "browseLocationsEmptyTitle"],
  [11, 500, "navSmartViewsSave", "navManageTags"],
  sections,
  [12, 500, "navStart", "browseChooseFolder", "browseLocationsRetry", "wbPaneLayoutSingle", "browsePlaceDesktop", "browsePlaceDownloads", "browsePlaceDocuments"],
  headings,
  [14, 560, "browsePlaceHome", "browsePlaceDesktop", "browsePlaceDownloads", "browsePlaceDocuments"]
];

export function prepareWorkspaceText(t: Translator) {
  if (!window.requestIdleCallback) return;
  const host = document.createElement("div");
  host.inert = true;
  host.setAttribute("aria-hidden", "true");
  host.style.cssText = "position:fixed;inset:0 auto auto 0;contain:strict;opacity:0;pointer-events:none;white-space:nowrap";
  // Do not keep requesting frames on a saturated renderer.
  const expires = performance.now() + 1500;
  let index = 0;
  let frame = 0;
  let idle = 0;
  function schedule() {
    idle = window.requestIdleCallback(prepare);
  }
  function prepare(deadline: IdleDeadline) {
    if (index === runs.length || document.hidden || performance.now() >= expires) {
      host.remove();
      return;
    }
    // One short batch per idle frame. Never force style or layout to populate
    // the cache, and let a busy renderer skip this optional work.
    if (deadline.timeRemaining() >= 3) {
      const run = runs[index++];
      const [size, weight, ...keys] = run;
      host.style.fontSize = size + "px";
      host.style.fontWeight = String(weight);
      // Match the tracked sidebar and start page headings without affecting normal labels.
      host.style.letterSpacing = run === headings ? ".02em" : run === sections ? ".05em" : "normal";
      host.replaceChildren(...keys.map(key => {
        const line = document.createElement("div");
        line.textContent = t(key);
        return line;
      }));
      if (!host.isConnected) document.body.append(host);
    }
    frame = window.requestAnimationFrame(schedule);
  }
  schedule();
  return () => {
    window.cancelIdleCallback(idle);
    window.cancelAnimationFrame(frame);
    host.remove();
  };
}
