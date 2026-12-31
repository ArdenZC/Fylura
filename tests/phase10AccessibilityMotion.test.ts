import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

function read(relativePath: string) {
  return readFileSync(resolve(relativePath), "utf8");
}

const settingsSectionPaths = [
  "src/views/settings/sections/GeneralSettingsSection.tsx",
  "src/views/settings/sections/AppearanceSettingsSection.tsx",
  "src/views/settings/sections/FileSourcesSettingsSection.tsx",
  "src/views/settings/sections/GlobalSearchSettingsSection.tsx",
  "src/views/settings/sections/GlobalIndexSettingsSection.tsx",
  "src/views/settings/sections/ManagedLibrarySettingsSection.tsx",
  "src/views/settings/sections/AutomationSettingsSection.tsx",
  "src/views/settings/sections/AISettingsSection.tsx",
  "src/views/settings/sections/PrivacyContentSettingsSection.tsx",
  "src/views/settings/sections/AboutSettingsSection.tsx",
  "src/views/settings/sections/PlatformDiagnosticsSettingsSection.tsx",
  "src/views/settings/sections/DeveloperDiagnosticsSection.tsx"
] as const;

describe("phase 10 motion and accessibility contracts", () => {
  it("honors reduced motion and keeps shared motion quiet", () => {
    const styles = read("src/styles.css");
    const sharedUi = read("src/views/shared/ui.ts");
    const allSource = readAllSource();

    expect(styles).toContain("@media (prefers-reduced-motion: reduce)");
    expect(styles).toContain("animation-duration: 0.001ms !important");
    expect(styles).toContain("transition-duration: 0.001ms !important");
    expect(sharedUi).toContain("opacity: 0");
    expect(sharedUi).toContain("y: 8");
    expect(sharedUi).toContain('filter: "blur(2px)"');
    expect(sharedUi).not.toContain("staggerChildren");
    expect(sharedUi).not.toContain("delayChildren");
    expect(allSource).not.toContain("scale-");
    expect(allSource).not.toContain("whileTap");
    expect(allSource).not.toContain("whileHover");
  });

  it("keeps shared controls semantically keyboard accessible", () => {
    const sharedUi = [
      read("src/views/shared/ui.ts"),
      read("src/components/ui/Button.tsx"),
      read("src/components/ui/Switch.tsx")
    ].join("\n");
    const commandModal = read("src/components/CommandModal.tsx");
    const settingsSurface = [
      read("src/views/settings/SettingsView.tsx"),
      ...settingsSectionPaths.map(read)
    ].join("\n");
    const settingsPrimitives = read("src/views/settings/components/SettingsPrimitives.tsx");
    const rulesList = read("src/views/rules/AutomationRuleList.tsx");

    expect(sharedUi).toContain('"aria-label": label');
    expect(sharedUi).toContain('"aria-checked": checked');
    expect(sharedUi).toContain('"aria-pressed": value === option.value');
    expect(commandModal).toContain("ModalPortal");
    expect(commandModal).toContain("onEscape={closeSpotlight}");
    expect(commandModal).not.toContain("cycleDialogFocus");
    expect(commandModal).toContain('event.key === "Enter" && activeResult');
    expect(commandModal).toContain('role="combobox"');
    expect(commandModal).toContain('role="listbox"');
    expect(commandModal).toContain('role="option"');
    expect(settingsPrimitives).toContain('role="switch"');
    expect(settingsPrimitives).toContain("aria-checked={checked}");
    expect(settingsPrimitives).toContain('role="radiogroup"');
    expect(settingsPrimitives).toContain('event.key === "ArrowRight"');
    expect(settingsSurface).toContain("SettingsSwitchControl");
    expect(settingsSurface).not.toContain("statusLabel={root.enabled ? t(\"enabled\") : t(\"disabled\")}");
    expect(rulesList).toContain("role=\"switch\"");
    expect(rulesList).toContain("aria-checked={rule.enabled}");
  });

  it("keeps icon-only and dangerous actions labelled", () => {
    const shellChrome = read("src/components/ShellChrome.tsx");
    const appShell = read("src/components/AppShell.tsx");
    const inspectorCard = read("src/views/fileLibrary/context/FileLibraryInspector.tsx");
    const settingsSurface = [
      read("src/views/settings/SettingsView.tsx"),
      ...settingsSectionPaths.map(read)
    ].join("\n");
    const rulesInspector = read("src/views/rules/AutomationRuleInspector.tsx");
    const commandModal = read("src/components/CommandModal.tsx");

    expect(shellChrome).toContain("aria-label={themeLabel}");
    expect(appShell).toContain('aria-label={t("close")}');
    expect(inspectorCard).toContain('aria-label={t("libraryPreviewClose")}');
    expect(inspectorCard).toContain('title={t("libraryPreviewClose")}');
    expect(commandModal).toContain('aria-label={t("commandClearSearch")}');
    expect(commandModal).toContain('title={t("commandClearSearch")}');
    expect(settingsSurface).toContain('title={t("deleteScanFolder")}');
    expect(settingsSurface).toContain('aria-label={t("deleteScanFolder")}');
    expect(settingsSurface).toContain('title={t("deleteSearchFolder")}');
    expect(settingsSurface).toContain('aria-label={t("deleteSearchFolder")}');
    expect(rulesInspector).toContain('title={t("deleteRule")}');
    expect(rulesInspector).toContain('aria-label={t("deleteRule")}');
  });

  it("keeps the File Library list and Inspector readable at the minimum desktop width", () => {
    const libraryView = read("src/views/fileLibrary/library/LibraryMode.tsx");
    const list = read("src/views/fileLibrary/list/SharedFileList.tsx");
    const inspector = read("src/views/fileLibrary/context/FileLibraryInspector.tsx");

    expect(libraryView).toContain("max-[1100px]:min-h-[340px]");
    expect(list).toContain("useVirtualizer");
    expect(list).toContain("aria-activedescendant");
    expect(list).toContain('role="listbox"');
    expect(inspector).toContain("max-w-xl");
  });
});

function readAllSource() {
  return [
    "src/components/AppShell.tsx",
    "src/components/CommandModal.tsx",
    "src/components/ShellChrome.tsx",
    "src/views/organize/OrganizeSuggestionsView.tsx",
    "src/views/rules/RulesView.tsx",
    "src/views/scanner/ScannerView.tsx",
    "src/views/settings/SettingsView.tsx",
    ...settingsSectionPaths,
    "src/views/shared/ui.ts",
    "src/views/timeline/TimelineView.tsx",
    "src/views/timeline/PreviewFileRow.tsx",
    "src/views/fileLibrary/context/FileLibraryInspector.tsx",
    "src/views/fileLibrary/library/LibraryMode.tsx"
  ].map(read).join("\n");
}
