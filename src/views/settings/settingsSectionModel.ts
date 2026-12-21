export const SETTINGS_SECTION_IDS = [
  "settings-general",
  "settings-files-scan",
  "settings-search",
  "settings-global-index",
  "settings-platform-diagnostics",
  "settings-managed-scopes",
  "settings-automation",
  "settings-ai",
  "settings-privacy",
  "settings-storage",
  "settings-about"
] as const;

export type SettingsSectionId = typeof SETTINGS_SECTION_IDS[number];

export const PROGRESSIVE_SETTINGS_SECTION_IDS = [
  "settings-global-index",
  "settings-platform-diagnostics",
  "settings-managed-scopes"
] as const satisfies readonly SettingsSectionId[];

const progressiveSectionIds = new Set<string>(PROGRESSIVE_SETTINGS_SECTION_IDS);

/** Workbench sections keep their original IDs for Settings search and deep links. */
export const SETTINGS_SECTION_GROUPS = [
  { id: "settings-general", label: "settingsNavGeneral", members: ["settings-general"] },
  { id: "settings-search", label: "settingsNavShortcuts", members: ["settings-search"] },
  { id: "settings-files", label: "settingsNavFiles", members: ["settings-files-scan", "settings-global-index", "settings-managed-scopes"] },
  { id: "settings-ai", label: "settingsNavAI", members: ["settings-ai", "settings-automation", "settings-privacy"] },
  { id: "settings-storage", label: "settingsNavStorage", members: ["settings-storage"] },
  { id: "settings-advanced", label: "settingsNavAdvanced", members: ["settings-platform-diagnostics", "settings-about"] },
] as const;

export const SETTINGS_NAV_SECTION_IDS = SETTINGS_SECTION_GROUPS.map((group) => group.id);

export function settingsGroupMemberIds(groupId: string): string[] {
  const group = SETTINGS_SECTION_GROUPS.find((candidate) => candidate.id === groupId);
  return group ? [...group.members] : [groupId];
}

export function isProgressiveSettingsSectionId(sectionId: string) {
  return progressiveSectionIds.has(sectionId);
}

export function settingsSectionRequestTarget(sectionId: string) {
  return sectionId === "settings-search-scope" ? "settings-search" : sectionId;
}

export function settingsNavigationSectionId(sectionId: string) {
  const target = settingsSectionRequestTarget(sectionId);
  const direct = SETTINGS_SECTION_IDS.find((candidate) => target === candidate || target.startsWith(`${candidate}-`));
  return direct ?? target;
}

export function settingsNavigationGroupId(sectionId: string) {
  const target = settingsNavigationSectionId(sectionId);
  const group = SETTINGS_SECTION_GROUPS.find((candidate) =>
    (candidate.members as readonly string[]).includes(target)
  );
  return group ? group.id : target;
}
