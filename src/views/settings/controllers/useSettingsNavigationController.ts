import { useCallback, useEffect, useRef, useState } from "react";
import { SETTINGS_SECTION_EVENT } from "../../../components/spotlight/commandRegistry";
import { scrollSettingsSectionIntoView } from "../components/SettingsPrimitives";
import {
  isProgressiveSettingsSectionId,
  settingsNavigationGroupId,
  settingsNavigationSectionId,
  settingsSectionRequestTarget
} from "../settingsSectionModel";

export { SETTINGS_SECTION_IDS } from "../settingsSectionModel";

type SettingsFocusOptions = { focusContent?: boolean };

/**
 * v3.40 §8.2: Settings renders one section at a time. Navigation is explicit
 * state instead of a scroll-spy, but deep links, focus placement, disclosure
 * reveal and the single scroll owner stay unchanged.
 */
export function useSettingsNavigationController(aiReady: boolean) {
  const [pendingTarget, setPendingTarget] = useState<string | null>(null);
  const [activeSettingsSection, setActiveSettingsSection] = useState("settings-general");
  const settingsScrollRef = useRef<HTMLDivElement | null>(null);

  const focusSettingsSection = useCallback((sectionId: string, options: SettingsFocusOptions = {}) => {
    const targetId = settingsSectionRequestTarget(sectionId);
    const sectionOwnerId = settingsNavigationSectionId(targetId);
    const navigationId = settingsNavigationGroupId(sectionOwnerId);
    setActiveSettingsSection(navigationId);
    setPendingTarget(options.focusContent === false ? null : targetId);
  }, []);

  // Wait for the section commit and asynchronous AI controls, not a fixed frame count.
  useEffect(() => {
    const container = settingsScrollRef.current;
    if (!pendingTarget || !container) return;
    const provider = pendingTarget === "settings-ai-provider";
    if (provider && !aiReady) return;
    const targetId = provider && container.querySelector("#settings-ai-provider:disabled")
      ? "settings-ai-mode"
      : pendingTarget;
    const sectionOwnerId = settingsNavigationSectionId(targetId);
    scrollSettingsSectionIntoView(container, targetId, {
      alignSection: targetId === "settings-ai-mode",
      revealContent: isProgressiveSettingsSectionId(sectionOwnerId) || targetId !== activeSettingsSection
    });
    setPendingTarget(null);
  }, [pendingTarget, activeSettingsSection, aiReady]);

  useEffect(() => {
    function handleSectionRequest(event: Event) {
      const sectionId = (event as CustomEvent<string>).detail;
      if (sectionId) focusSettingsSection(sectionId);
    }

    window.addEventListener(SETTINGS_SECTION_EVENT, handleSectionRequest);
    // The initial state owns the default. Replaying this effect must preserve a consumed deep link.
    try {
      const pendingSection = window.sessionStorage.getItem(SETTINGS_SECTION_EVENT);
      if (pendingSection) {
        window.sessionStorage.removeItem(SETTINGS_SECTION_EVENT);
        focusSettingsSection(pendingSection);
      }
    } catch {
      // In-memory events still work when storage is unavailable.
    }
    return () => window.removeEventListener(SETTINGS_SECTION_EVENT, handleSectionRequest);
  }, [focusSettingsSection]);

  return { activeSettingsSection, focusSettingsSection, settingsScrollRef };
}
