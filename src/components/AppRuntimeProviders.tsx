import { useCallback, useEffect, useLayoutEffect, useMemo, useState, type ReactNode } from "react";
import { tauriApi } from "../api/tauriApi";
import { ChromeProvider, RulesProvider, RuntimeCapabilitiesProvider, SettingsProvider } from "../contexts/AppContexts";
import { useAppChrome } from "../hooks/useAppChrome";
import { AppUpdates } from "./AppUpdates";
import { useFsWatcher } from "../hooks/useFsWatcher";
import { useRuntimeSettings } from "../hooks/useRuntimeSettings";
import { useRuntimeRules } from "../hooks/useRulePersistence";
import { useWindowBehavior } from "../hooks/useWindowBehavior";
import { makeTranslator } from "../i18n";
import { useAppStore } from "../store/useAppStore";
import { useManagedScope, refreshManagedViews } from "../store/managedScope";
import { useOperationQueueStore } from "../store/useOperationQueueStore";
import { useScanManagerStore } from "../store/useScanManagerStore";
import { readableError } from "../utils/viewHelpers";
import type { RuntimeCapabilities } from "../types/domain";

export function AppRuntimeProviders({ children }: { children: ReactNode }) {
  const language = useAppStore((state) => state.language);
  const setLanguage = useAppStore((state) => state.setLanguage);
  const theme = useAppStore((state) => state.theme);
  const setTheme = useAppStore((state) => state.setTheme);
  const view = useAppStore((state) => state.view);
  const setView = useAppStore((state) => state.setView);
  const showError = useAppStore((state) => state.showError);
  const showSuccess = useAppStore((state) => state.showSuccess);
  const [runtimeCapabilities, setRuntimeCapabilities] = useState<RuntimeCapabilities | null>(null);
  const [isLoadingCapabilities, setIsLoadingCapabilities] = useState(true);
  const t = useMemo(() => makeTranslator(language), [language]);

  useEffect(() => {
    let disposed = false;
    setIsLoadingCapabilities(true);
    void Promise.resolve().then(() => disposed ? null : tauriApi.getRuntimeCapabilities())
      .then((capabilities) => {
        if (disposed) return;
        setRuntimeCapabilities(capabilities);
      })
      .catch(() => {
        // Capability lookup is defense in depth. Mutating surfaces remain
        // fail-closed on platforms that report an unavailable mutation code.
        if (!disposed) setRuntimeCapabilities(null);
      })
      .finally(() => {
        if (!disposed) setIsLoadingCapabilities(false);
      });
    return () => {
      disposed = true;
    };
  }, []);
  useLayoutEffect(() => {
    if (typeof document !== "undefined") {
      document.documentElement.lang = language === "zh" ? "zh-CN" : "en";
    }
  }, [language]);
  const reportWindowActionError = useCallback(
    (error: unknown) => showError(`${t("windowActionFailed")}：${readableError(error)}`),
    [showError, t]
  );

  const { settingsContextValue, persistedSettings, setCloseBehavior } = useRuntimeSettings(t);
  const { settings: appSettings, isLoadingSettings, updateSettings } = settingsContextValue;
  const appChrome = useAppChrome({
    theme,
    setTheme,
    setLanguage,
    searchHotkey: appSettings.searchHotkey
  });
  const {
    commandInputRef,
    isCommandOpen,
    setIsCommandOpen,
    platform,
    isWindows,
    effectiveTheme,
    hotkeyLabel,
    isSearchMode
  } = appChrome;
  const rulesContextValue = useRuntimeRules(t, isSearchMode);
  const scanEnabled = view === "scanner" || persistedSettings.defaultScanFolders.some((root) => root.enabled);
  useFsWatcher({ onRefreshData: refreshManagedViews, onError: showError, enabled: !isSearchMode && scanEnabled });

  useEffect(() => {
    if (isSearchMode || isLoadingSettings) return;
    useScanManagerStore.getState().setDefaultScanRoots(persistedSettings.defaultScanFolders);
    useManagedScope.getState().adoptConfiguredRootsIfScopeEmpty(persistedSettings.defaultScanFolders);
  }, [isLoadingSettings, isSearchMode, persistedSettings.defaultScanFolders]);

  // ADR-0016 / M0-B: retained roots and backgroundIndexOnStartup are
  // compatibility data, not an instruction to start Managed Scan when Files
  // opens. Explicit Settings/Scanner actions retain the existing queue/API.

  useEffect(() => {
    if (isSearchMode) return;

    let disposed = false;
    let unlisten: (() => void) | undefined;

    queueMicrotask(() => {
      if (disposed) return;
      void tauriApi.onGlobalHotkeyRegistrationFailed((payload) => {
        if (disposed) return;
        useAppStore.getState().setGlobalHotkeyError(payload.message);
      }).then((dispose) => {
        if (disposed) dispose();
        else unlisten = dispose;
      }).catch((error) => {
        if (!disposed) showError(readableError(error));
      });
    });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [isSearchMode, showError]);

  const windowBehavior = useWindowBehavior({
    closeBehavior: appSettings.closeBehavior,
    setCloseBehavior,
    lastView: view,
    onError: reportWindowActionError
  });
  const {
    closeBehavior,
    isCloseChoiceOpen,
    onCancelCloseChoice,
    handleWindowAction,
    requestClose,
    resolveCloseChoice
  } = windowBehavior;

  const chromeContextValue = useMemo(() => ({
    commandInputRef,
    isCommandOpen,
    setIsCommandOpen,
    platform,
    isWindows,
    effectiveTheme,
    hotkeyLabel,
    isSearchMode,
    closeBehavior,
    setCloseBehavior,
    isCloseChoiceOpen,
    onCancelCloseChoice,
    handleWindowAction,
    requestClose,
    resolveCloseChoice,
    language,
    setLanguage,
    theme,
    setTheme,
    view,
    setView,
    onError: showError,
    t
  }), [
    commandInputRef,
    isCommandOpen,
    setIsCommandOpen,
    platform,
    isWindows,
    effectiveTheme,
    hotkeyLabel,
    isSearchMode,
    closeBehavior,
    setCloseBehavior,
    isCloseChoiceOpen,
    onCancelCloseChoice,
    handleWindowAction,
    requestClose,
    resolveCloseChoice,
    language,
    setLanguage,
    theme,
    setTheme,
    view,
    setView,
    showError,
    t
  ]);

  const runtimeCapabilitiesContextValue = useMemo(() => ({
    capabilities: runtimeCapabilities,
    isLoadingCapabilities
  }), [isLoadingCapabilities, runtimeCapabilities]);

  return (
    <ChromeProvider value={chromeContextValue}>
      <RuntimeCapabilitiesProvider value={runtimeCapabilitiesContextValue}>
        <StoreRuntimeBootstrapper enabled={!isSearchMode} scanEnabled={scanEnabled} />
        <SettingsProvider value={settingsContextValue}>
          <AppUpdates
            enabled={Boolean(persistedSettings.automaticUpdates)}
            ready={!isSearchMode && !isLoadingSettings}
            save={(automaticUpdates) => updateSettings({ automaticUpdates })}
            chinese={language === "zh"}
            notify={showSuccess}
            t={t}
          >
            <RulesProvider value={rulesContextValue}>{children}</RulesProvider>
          </AppUpdates>
        </SettingsProvider>
      </RuntimeCapabilitiesProvider>
    </ChromeProvider>
  );
}

function StoreRuntimeBootstrapper({ enabled, scanEnabled }: { enabled: boolean; scanEnabled: boolean }) {
  // Only the main window lifetime owns event registrations. Moving between
  // views must not interrupt progress for work already admitted by Rust.
  useEffect(() => {
    if (!enabled) return;
    return () => {
      useScanManagerStore.getState().releaseScanListeners();
      useOperationQueueStore.getState().releaseOperationListeners();
    };
  }, [enabled]);

  const initializeScanListeners = useScanManagerStore((state) => state.initializeScanListeners);
  const initializeOperationQueue = useOperationQueueStore((state) => state.initializeOperationQueue);

  useEffect(() => {
    if (!enabled) return;
    let closed = false;
    queueMicrotask(() => {
      if (closed) return;
      if (scanEnabled) void initializeScanListeners();
      void initializeOperationQueue();
    });
    return () => { closed = true; };
  }, [enabled, scanEnabled, initializeScanListeners, initializeOperationQueue]);

  return null;
}
