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
  "settings-about"
] as const;

export type SettingsSectionId = typeof SETTINGS_SECTION_IDS[number];

export const PROGRESSIVE_SETTINGS_SECTION_IDS = [
  "settings-global-index",
  "settings-platform-diagnostics",
  "settings-managed-scopes"
] as const satisfies readonly SettingsSectionId[];

const progressiveSectionIds = new Set<string>(PROGRESSIVE_SETTINGS_SECTION_IDS);

/**
 * 一级分区：10 个小分区并为 6 个。
 * 每个分组保留原来的 section 作为「子标题」，配置项与锚点 id 全部不变，
 * 深链仍然落到原来的 section，只是左侧导航按组选中。
 */
export const SETTINGS_SECTION_GROUPS = [
  { id: "settings-general", members: ["settings-general"] },
  { id: "settings-files", members: ["settings-files-scan", "settings-automation"] },
  { id: "settings-search", members: ["settings-search"] },
  { id: "settings-ai", members: ["settings-global-index", "settings-managed-scopes", "settings-ai"] },
  { id: "settings-advanced", members: ["settings-platform-diagnostics", "settings-privacy"] },
  { id: "settings-about", members: ["settings-about"] }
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
