import { AppearanceControls } from "../../../appearance/AppearanceControls";
import { WindowsFileManagerSetting } from "./WindowsFileManagerSetting";
import type { AISettings, CloseBehavior, FolderNamingLanguage, SearchScopeMode } from "../../../types/domain";
import type { Language } from "../../../i18n";
import type { Density, ThemeMode } from "../../../types/ui";
import type { Translator } from "../../../types/ui";
import { ShieldCheck } from "lucide-react";
import { quietText } from "../../shared/ui";
import {
  SettingsControlGroup,
  SettingsInlineMessage,
  SettingsSegmentedRow,
  SettingsRow,
  SettingsSection,
  SettingsSwitch
} from "../components/SettingsPrimitives";

export interface GeneralSettingsSectionProps {
  windows?: boolean;
  t: Translator;
  closeBehavior: CloseBehavior;
  onCloseBehavior: (value: CloseBehavior) => void;
  backgroundIndexOnStartup: boolean;
  onBackgroundIndexOnStartup: (value: boolean) => void;
  launchAtLogin: boolean;
  onLaunchAtLogin: (value: boolean) => void;
  language: Language;
  onLanguage: (value: Language) => void;
  theme: ThemeMode;
  onTheme: (value: ThemeMode) => void;
  density: Density;
  onDensity: (value: Density) => void;
  aiSettings: Pick<AISettings, "enabled" | "provider"> | null;
  onOpenAISettings: () => void;
  folderNamingLanguage: FolderNamingLanguage;
  onFolderNamingLanguage: (value: FolderNamingLanguage) => void;
  searchHotkeyLabel: string;
  folderFilterHotkeyLabel: string;
  onOpenSearchSettings: () => void;
  searchScopeMode?: SearchScopeMode;
  onSearchScopeMode?: (value: SearchScopeMode) => void;
}

const shortcutKey = "rounded border border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--zc-text-secondary)]";

function ShortcutKeycaps({ label }: { label: string }) {
  const parts = label.split(/\s*\+\s*|\s+/u).filter(Boolean);
  return (
    <span className="inline-flex items-center gap-1">
      {parts.map((part, idx) => (
        <span key={`${part}-${idx}`} className="inline-flex items-center gap-1">
          {idx > 0 ? <span className="text-[11px] text-[var(--zc-text-tertiary)]">+</span> : null}
          <kbd className={shortcutKey}>{part}</kbd>
        </span>
      ))}
    </span>
  );
}

export function GeneralSettingsSection({
  windows,
  t,
  closeBehavior,
  onCloseBehavior,
  launchAtLogin,
  onLaunchAtLogin,
  language,
  onLanguage,
  theme,
  onTheme,
  density,
  onDensity,
  aiSettings,
  onOpenAISettings,
  folderNamingLanguage,
  onFolderNamingLanguage,
  searchHotkeyLabel,
  folderFilterHotkeyLabel,
  onOpenSearchSettings,
  searchScopeMode,
  onSearchScopeMode
}: GeneralSettingsSectionProps) {
  return (
    <SettingsSection id="settings-general" title={t("settingsNavGeneral")} description={t("settingsGeneralDesc")}>
      <SettingsControlGroup className="zc-settings-interface-group" title={t("settingsInterface")}>
        <SettingsSegmentedRow
          id="settings-language"
          label={t("language")}
          description={t("languageDesc")}
          value={language}
          options={[
            { value: "zh" as const, label: t("languageChinese") },
            { value: "en" as const, label: t("languageEnglish") }
          ]}
          onChange={onLanguage}
        />
        <SettingsSegmentedRow
          id="settings-folder-naming"
          label={t("folderNaming")}
          description={t("folderNamingDesc")}
          controlWidth="wide"
          value={folderNamingLanguage}
          options={[
            { value: "en" as const, label: t("englishFolderNames") },
            { value: "zh" as const, label: t("chineseFolderNames") }
          ]}
          onChange={onFolderNamingLanguage}
        />
        <SettingsSegmentedRow
          id="settings-theme"
          label={t("appearance")}
          description={t("appearanceDesc")}
          controlWidth="wide"
          value={theme}
          options={[
            { value: "system" as const, label: t("systemTheme") },
            { value: "light" as const, label: t("lightTheme") },
            { value: "dark" as const, label: t("darkTheme") }
          ]}
          onChange={onTheme}
        />
        <SettingsSegmentedRow
          id="settings-density"
          label={t("density")}
          description={t("densityDesc")}
          value={density}
          options={[
            { value: "default" as const, label: t("densityDefault") },
            { value: "compact" as const, label: t("densityCompact") }
          ]}
          onChange={onDensity}
        />
        <details className="ap-settings" id="settings-wallpaper" data-settings-item
          data-settings-search-label={t("glassStudio")}
          data-settings-search-description={[t("glassLiquid"), t("glassClassic"), t("glassClarity"), t("glassBlur")].join(" ")}>
          <summary>{t("glassStudio")}</summary>
          <AppearanceControls t={t} />
        </details>
        <SettingsSegmentedRow
          id="settings-close-behavior"
          label={t("closeBehavior")}
          description={t("closeBehaviorDesc")}
          controlWidth="wide"
          value={closeBehavior}
          options={[
            { value: "ask" as const, label: t("askEveryTime") },
            { value: "minimize" as const, label: t("minimizeToTray") },
            { value: "quit" as const, label: t("quitApp") }
          ]}
          onChange={onCloseBehavior}
        />
      </SettingsControlGroup>

      <SettingsControlGroup title={t("settingsWorkspaceSearch")}>
        {searchScopeMode && onSearchScopeMode ? (
          <SettingsSegmentedRow
            id="settings-general-search-scope"
            label={t("searchScopeSettings")}
            description={t("searchScopeSettingsDesc")}
            controlWidth="wide"
            value={searchScopeMode}
            options={[
              { value: "all" as const, label: t("searchScopeAllIndexed") },
              { value: "current_scan" as const, label: t("searchScopeCurrentScan") },
              { value: "custom_roots" as const, label: t("searchScopeCustomRoots") }
            ]}
            onChange={onSearchScopeMode}
          />
        ) : null}
        <SettingsRow label={t("searchHotkey")} description={t("searchHotkeyDesc")}>
          <div className="flex flex-wrap items-center justify-end gap-2">
            <ShortcutKeycaps label={searchHotkeyLabel} />
            <button type="button" className="zc-settings-ai-configure" onClick={onOpenSearchSettings} aria-label={t("settingsEditSearchShortcut")}>
              {t("changeHotkey")}
            </button>
          </div>
        </SettingsRow>
        <SettingsRow label={t("settingsFolderFilterShortcut")} description={t("settingsFolderFilterShortcutDesc")}>
          <ShortcutKeycaps label={folderFilterHotkeyLabel} />
        </SettingsRow>
      </SettingsControlGroup>

      <SettingsControlGroup className="zc-settings-workspace-group" title={t("settingsFilesWorkspace")} description={t("settingsFilesWorkspaceDesc")}>
        <span className="sr-only">{t("settingsStartup")}</span>
        {windows && <WindowsFileManagerSetting t={t} />}
        <SettingsRow label={t("quickPreviewSetting")} description={t("quickPreviewSettingDesc")}>
          <span data-settings-capability-status className={quietText}>{t("quickPreviewSettingStatus")}</span>
        </SettingsRow>
        <SettingsSwitch
          id="settings-launch-at-login"
          label={t("launchAtLogin")}
          description={t("launchAtLoginDesc")}
          checked={launchAtLogin}
          onChange={onLaunchAtLogin}
        />
      </SettingsControlGroup>

      <SettingsControlGroup className="zc-settings-ai-group" title={t("settingsAIPrivacy")}>
        <SettingsInlineMessage tone={aiSettings?.enabled && aiSettings.provider !== "ollama" ? "info" : "warning"}>
          <div className="zc-settings-ai-notice">
            <ShieldCheck size={15} aria-hidden="true" />
            <div>
              <strong>{t(aiSettings?.enabled && aiSettings.provider !== "ollama" ? "settingsAIPrivacyCloudOn" : "settingsAIPrivacyCloudOff")}</strong>
              <p>{t(aiSettings?.enabled && aiSettings.provider !== "ollama" ? "settingsAIPrivacyCloudOnDesc" : "settingsAIPrivacyCloudOffDesc")}</p>
            </div>
          </div>
        </SettingsInlineMessage>
        <SettingsRow label={t("settingsAIPrivacyProvider")} description={t("settingsAIPrivacyProviderDesc")}>
          <button type="button" className="zc-settings-ai-configure" onClick={onOpenAISettings}>{t("settingsConfigure")}</button>
        </SettingsRow>
      </SettingsControlGroup>
    </SettingsSection>
  );
}
