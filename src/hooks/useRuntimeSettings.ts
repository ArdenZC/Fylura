import { useCallback, useMemo } from "react";
import { tauriApi } from "../api/tauriApi";
import { useAppStore } from "../store/useAppStore";
import { defaultScanRootSettingsEqual, useAppSettings } from "./useAppSettings";
import { localizedStableError, readableError } from "../utils/viewHelpers";
import type { Translator } from "../types/ui";
import type { CloseBehavior, FolderNamingLanguage, OrganizeRootMode, RestoreRetentionDays, ScanRootSetting, SearchRootSetting, SearchScopeMode } from "../types/domain";

export function useRuntimeSettings(t: Translator) {
  const showError = useAppStore((state) => state.showError);
  const formatSettingsLoadError = useCallback(
    (error: unknown) => `${t("settingsLoadFailed")}：${localizedStableError(error, t)}`,
    [t]
  );
  const formatSettingsSaveError = useCallback(
    (error: unknown) => {
      const detail = localizedStableError(error, t);
      return detail.startsWith(t("settingsSaveFailed"))
        ? detail
        : `${t("settingsSaveFailed")}：${detail}`;
    },
    [t]
  );
  const appSettingsState = useAppSettings({
    isDatabaseReady: true,
    onError: showError,
    formatLoadError: formatSettingsLoadError,
    formatSaveError: formatSettingsSaveError
  });
  const {
    settings: appSettings,
    persistedSettings,
    isLoadingSettings,
    updateSettings,
    updateSettingsWithResult
  } = appSettingsState;
  const setCloseBehavior = useCallback(
    async (next: CloseBehavior) => {
      const savedSettings = await updateSettings({ closeBehavior: next });
      return savedSettings.closeBehavior === next;
    },
    [updateSettings]
  );
  const setFolderNamingLanguage = useCallback(
    async (next: FolderNamingLanguage) => {
      const savedSettings = await updateSettings({ folderNamingLanguage: next });
      return savedSettings.folderNamingLanguage === next;
    },
    [updateSettings]
  );
  const setDefaultScanFolders = useCallback(
    async (next: ScanRootSetting[]) => {
      const result = await updateSettingsWithResult({ defaultScanFolders: next });
      const rootsMatch = defaultScanRootSettingsEqual(result.settings.defaultScanFolders, next);
      if (result.persisted && !rootsMatch) {
        showError(`${t("settingsSaveFailed")} (${t("settingsFailureCode")}: unknown_failure)`);
      }
      return result.persisted && rootsMatch;
    },
    [showError, t, updateSettingsWithResult]
  );
  const setRestoreRetentionDays = useCallback(
    async (next: RestoreRetentionDays) => {
      const savedSettings = await updateSettings({ restoreRetentionDays: next });
      return savedSettings.restoreRetentionDays === next;
    },
    [updateSettings]
  );
  const setLaunchAtLogin = useCallback(
    async (next: boolean) => {
      const savedSettings = await updateSettings({ launchAtLogin: next });
      return savedSettings.launchAtLogin === next;
    },
    [updateSettings]
  );
  const setBackgroundIndexOnStartup = useCallback(
    async (next: boolean) => {
      const savedSettings = await updateSettings({ backgroundIndexOnStartup: next });
      return savedSettings.backgroundIndexOnStartup === next;
    },
    [updateSettings]
  );
  const setSearchHotkey = useCallback(
    async (next: string) => {
      const previous = appSettings.searchHotkey;
      try {
        const status = await tauriApi.registerGlobalSearchHotkey(next);
        useAppStore.getState().setGlobalHotkeyError(status.error ?? "");
        if (
          !status.registered
          || status.effectiveAccelerator !== next
          || status.error
        ) {
          if (status.error) showError(status.error);
          return false;
        }
      } catch (error) {
        const message = readableError(error);
        useAppStore.getState().setGlobalHotkeyError(message);
        showError(message);
        return false;
      }

      const savedSettings = await updateSettings({ searchHotkey: next });
      if (savedSettings.searchHotkey === next) return true;

      try {
        const rollbackStatus = await tauriApi.registerGlobalSearchHotkey(previous);
        useAppStore.getState().setGlobalHotkeyError(rollbackStatus.error ?? "");
        if (!rollbackStatus.registered) {
          const message = rollbackStatus.error ?? "Failed to restore the previous global hotkey.";
          useAppStore.getState().setGlobalHotkeyError(message);
          showError(message);
        }
      } catch (error) {
        const message = `Failed to restore the previous global hotkey: ${readableError(error)}`;
        useAppStore.getState().setGlobalHotkeyError(message);
        showError(message);
      }
      return false;
    },
    [appSettings.searchHotkey, showError, updateSettings]
  );
  const setSearchScopeMode = useCallback(
    async (next: SearchScopeMode) => {
      const savedSettings = await updateSettings({ searchScopeMode: next });
      return savedSettings.searchScopeMode === next;
    },
    [updateSettings]
  );
  const setCustomSearchRoots = useCallback(
    async (next: SearchRootSetting[]) => {
      const savedSettings = await updateSettings({ customSearchRoots: next });
      return arraysEqual(savedSettings.customSearchRoots, next);
    },
    [updateSettings]
  );
  const setOrganizeRootMode = useCallback(
    async (next: OrganizeRootMode) => {
      const savedSettings = await updateSettings({ organizeRootMode: next });
      return savedSettings.organizeRootMode === next;
    },
    [updateSettings]
  );
  const setOrganizeRootPath = useCallback(
    async (next?: string) => {
      const normalized = normalizeOptionalPath(next);
      const savedSettings = await updateSettings({ organizeRootPath: normalized });
      return normalizeOptionalPath(savedSettings.organizeRootPath) === normalized;
    },
    [updateSettings]
  );
  const settingsContextValue = useMemo(() => ({
    settings: appSettings,
    isLoadingSettings,
    updateSettings,
    setFolderNamingLanguage,
    setDefaultScanFolders,
    setRestoreRetentionDays,
    setLaunchAtLogin,
    setBackgroundIndexOnStartup,
    setSearchHotkey,
    setSearchScopeMode,
    setCustomSearchRoots,
    setOrganizeRootMode,
    setOrganizeRootPath
  }), [
    appSettings,
    isLoadingSettings,
    updateSettings,
    setFolderNamingLanguage,
    setDefaultScanFolders,
    setRestoreRetentionDays,
    setLaunchAtLogin,
    setBackgroundIndexOnStartup,
    setSearchHotkey,
    setSearchScopeMode,
    setCustomSearchRoots,
    setOrganizeRootMode,
    setOrganizeRootPath
  ]);
  return { settingsContextValue, persistedSettings, setCloseBehavior };
}

function arraysEqual<T>(left: readonly T[], right: readonly T[]) {
  return JSON.stringify(left) === JSON.stringify(right);
}

function normalizeOptionalPath(path?: string | null) {
  const normalized = path?.trim().replace(/\\+/g, "/").replace(/\/+$/g, "");
  return normalized || undefined;
}
