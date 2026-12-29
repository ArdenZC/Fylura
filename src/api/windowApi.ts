import { invokeCommand, listenTo, type EventHandler } from "./core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type { GlobalHotkeyErrorPayload, GlobalHotkeyStatus, MainWindowReadyRequest, SearchWindowSnapshot } from "./types";
import type { SearchNavigatePayload, SearchSettingsTarget } from "../utils/searchNavigation";
import type { View } from "../types/ui";
import type { GlobalSearchFilters } from "../types/domain";

export interface SearchContinuation {
  id: string;
  query: string;
  filters: GlobalSearchFilters;
}

export interface SearchNavigationAcknowledgement {
  generation: number;
  nonce: number;
  sessionId: number | null;
  revision: number | null;
  applied: boolean;
}

export type WindowsFileManagerStatus = "unavailable" | "disabled" | "enabled" | "conflict" | "partial";
export type WindowsFolderRequest = { path: string | null };

export interface AppUpdateStatus {
  latest: string | null;
  available: boolean;
  installable: boolean;
}

export const windowApi = {
  checkAppUpdate(): Promise<AppUpdateStatus> {
    return invokeCommand("check_app_update");
  },
  installAppUpdate(version: string, chinese: boolean): Promise<boolean> {
    return invokeCommand("install_app_update", { version, chinese });
  },
  getWindowsFileManagerStatus(): Promise<WindowsFileManagerStatus> {
    return invokeCommand("get_windows_file_manager_status");
  },
  setWindowsFileManager(enabled: boolean): Promise<WindowsFileManagerStatus> {
    return invokeCommand("set_windows_file_manager", { enabled });
  },
  takeWindowsFolderRequest(): Promise<WindowsFolderRequest | null> {
    return invokeCommand("take_windows_folder_request");
  },
  onWindowsFolderAvailable(handler: EventHandler<null>): Promise<UnlistenFn> {
    return listenTo("windows-folder-available", handler);
  },
  getGlobalHotkeyStatus(): Promise<GlobalHotkeyStatus | null> {
    return invokeCommand<GlobalHotkeyStatus | null>("get_global_hotkey_status");
  },
  registerGlobalSearchHotkey(accelerator: string): Promise<GlobalHotkeyStatus> {
    return invokeCommand<GlobalHotkeyStatus>("register_global_search_hotkey", { accelerator });
  },
  quitApp(): Promise<void> {
    return invokeCommand<void>("quit_app");
  },
  enterBackground(lastView: View): Promise<void> {
    return invokeCommand<void>("enter_background", { lastView: lastView === "safe_trash" ? "restore" : lastView });
  },
  activateSearchResult(
    view: View,
    fileId: string | null,
    snapshot?: Pick<SearchWindowSnapshot, "sessionId" | "revision">,
    settingsTarget?: SearchSettingsTarget | null,
    globalEntryId?: string,
    continuationId?: string
  ): Promise<void> {
    return invokeCommand<void>("activate_search_result", {
      request: {
        sessionId: snapshot?.sessionId ?? null,
        expectedRevision: snapshot?.revision ?? null,
        view,
        fileId,
        settingsTarget: settingsTarget ?? null,
        ...(globalEntryId === undefined ? {} : { globalEntryId }),
        ...(continuationId === undefined ? {} : { continuationId })
      }
    });
  },
  getSearchWindowState(): Promise<SearchWindowSnapshot> {
    return invokeCommand<SearchWindowSnapshot>("get_search_window_state");
  },
  searchWindowReady(snapshot: SearchWindowSnapshot): Promise<SearchWindowSnapshot> {
    return invokeCommand<SearchWindowSnapshot>("search_window_ready", { request: { sessionId: snapshot.sessionId, expectedRevision: snapshot.revision } });
  },
  resizeSearchWindow(snapshot: SearchWindowSnapshot, expanded: boolean): Promise<SearchWindowSnapshot> {
    return invokeCommand<SearchWindowSnapshot>("resize_search_window", { request: { sessionId: snapshot.sessionId, expectedRevision: snapshot.revision, expanded } });
  },
  hideSearchWindow(snapshot: SearchWindowSnapshot): Promise<SearchWindowSnapshot> {
    return invokeCommand<SearchWindowSnapshot>("hide_search_window_command", { request: { sessionId: snapshot.sessionId, expectedRevision: snapshot.revision } });
  },
  markMainWindowReady(ready: boolean): Promise<void> {
    return invokeCommand<void>("mark_main_window_ready", { ready });
  },
  acknowledgeMainWindowReady(nonce: number): Promise<SearchContinuation | null> {
    return invokeCommand<SearchContinuation | null>("acknowledge_main_window_ready", { nonce });
  },
  acknowledgeSearchNavigation(request: SearchNavigationAcknowledgement): Promise<void> {
    return invokeCommand<void>("acknowledge_search_navigation", { request });
  },
  onSearchNavigate(handler: EventHandler<SearchNavigatePayload>): Promise<UnlistenFn> {
    return listenTo("search-navigate", handler);
  },
  onSearchWindowState(handler: EventHandler<SearchWindowSnapshot>): Promise<UnlistenFn> {
    return listenTo("search-window-state", handler);
  },
  onMainWindowReadyRequest(handler: EventHandler<MainWindowReadyRequest>): Promise<UnlistenFn> {
    return listenTo("search-main-ready-request", handler);
  },
  onGlobalHotkeyRegistrationFailed(handler: EventHandler<GlobalHotkeyErrorPayload>): Promise<UnlistenFn> {
    return listenTo("global-hotkey-registration-failed", handler);
  },
  onMainSearchRequested(handler: EventHandler<void>): Promise<UnlistenFn> {
    return listenTo("main-search-requested", handler);
  },
  onMainWindowCloseRequested(handler: EventHandler<void>): Promise<UnlistenFn> {
    return listenTo("main-window-close-requested", handler);
  }
};

export type WindowApi = typeof windowApi;
