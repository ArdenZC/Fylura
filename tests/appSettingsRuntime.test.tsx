// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRuntimeSettings } from "../src/hooks/useRuntimeSettings";
import { makeTranslator } from "../src/i18n";
import { createScanRootSetting, DEFAULT_APP_SETTINGS, useAppSettings } from "../src/hooks/useAppSettings";

const settingsMocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  saveSettings: vi.fn(),
  register: vi.fn(),
  registration: vi.fn(),
  onError: vi.fn()
}));

vi.mock("../src/api/tauriApi", () => ({
  tauriApi: {
    getSettings: settingsMocks.getSettings,
    registerGlobalSearchHotkey: settingsMocks.register,
    getGlobalHotkeyStatus: settingsMocks.registration,
    saveSettings: settingsMocks.saveSettings
  }
}));

describe("useAppSettings load and save epochs", () => {
  let root: ReturnType<typeof createRoot> | undefined;
  let latest: ReturnType<typeof useAppSettings> | undefined;

  beforeEach(() => {
    settingsMocks.getSettings.mockReset();
    settingsMocks.saveSettings.mockReset();
    settingsMocks.register.mockReset();
    settingsMocks.registration.mockReset();
    settingsMocks.onError.mockReset();
    latest = undefined;
  });

  afterEach(() => {
    root?.unmount();
    root = undefined;
  });

  function status(effectiveAccelerator: string, revision: number) {
    return { effectiveAccelerator, registered: true, revision, error: null };
  }

  async function renderRuntimeSettings() {
    let current!: ReturnType<typeof useRuntimeSettings>;
    const t = makeTranslator("en");
    function Harness() {
      current = useRuntimeSettings(t);
      return null;
    }
    root = createRoot(document.createElement("div"));
    await act(async () => { root?.render(createElement(Harness)); });
    return () => current;
  }

  it("holds hotkey registration, persistence and compensation in one settings queue slot", async () => {
    const first = { settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Alt+K" }, revision: 2 };
    const last = { settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Alt+P" }, revision: 3 };
    const rollback = deferred<ReturnType<typeof status>>();
    settingsMocks.getSettings.mockResolvedValueOnce(versionedSettings()).mockResolvedValue(first);
    settingsMocks.register.mockResolvedValueOnce(status("Alt+K", 1)).mockResolvedValueOnce(status("Alt+J", 2))
      .mockReturnValueOnce(rollback.promise).mockResolvedValueOnce(status("Alt+P", 4));
    settingsMocks.registration.mockResolvedValue(status("Alt+J", 2));
    settingsMocks.saveSettings.mockResolvedValueOnce(first).mockRejectedValueOnce(new Error("save_failed")).mockResolvedValueOnce(last);
    const read = await renderRuntimeSettings();
    const update = read().settingsContextValue.setSearchHotkey;
    await act(async () => {
      const changes = Promise.all([update("Alt+K"), update("Alt+J"), update("Alt+P")]);
      await flushPromises();
      expect(settingsMocks.register.mock.calls).toEqual([["Alt+K"], ["Alt+J"], ["Alt+K"]]);
      expect(settingsMocks.saveSettings).toHaveBeenCalledTimes(2);
      rollback.resolve(status("Alt+K", 3));
      expect(await changes).toEqual([true, false, true]);
    });
    expect(settingsMocks.register).toHaveBeenLastCalledWith("Alt+P");
    expect(settingsMocks.saveSettings).toHaveBeenLastCalledWith({ settings: last.settings, expectedRevision: 2 });
    expect(read().persistedSettings.searchHotkey).toBe("Alt+P");
  });

  it("does not replay a conflicting hotkey or roll back a newer native revision", async () => {
    const newest = { settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Alt+N" }, revision: 8 };
    settingsMocks.getSettings.mockResolvedValueOnce(versionedSettings()).mockResolvedValue(newest);
    settingsMocks.register.mockResolvedValueOnce(status("Alt+K", 6));
    settingsMocks.registration.mockResolvedValue(status("Alt+N", 7));
    settingsMocks.saveSettings.mockRejectedValueOnce(new Error("settings_revision_conflict"));
    const read = await renderRuntimeSettings();
    await act(async () => { expect(await read().settingsContextValue.setSearchHotkey("Alt+K")).toBe(false); });
    expect(settingsMocks.register).toHaveBeenCalledTimes(1);
    expect(settingsMocks.saveSettings).toHaveBeenCalledTimes(1);
    expect(read().persistedSettings.searchHotkey).toBe("Alt+N");
  });

  it("rejects a settings change after initial load failure without switching the delete destination", async () => {
    settingsMocks.getSettings.mockRejectedValue(new Error("load_failed"));
    root = createRoot(document.createElement("div"));
    await act(async () => {
      root?.render(createElement(SettingsHarness, { onState: (state) => { latest = state; } }));
    });
    expect(settingsMocks.onError).toHaveBeenCalledWith("en load failed");
    await act(async () => {
      await expect(latest!.updateSettingsWithResult({ deleteDestination: "system_trash" }))
        .resolves.toEqual({ settings: DEFAULT_APP_SETTINGS, persisted: false });
    });
    expect(settingsMocks.saveSettings).not.toHaveBeenCalled();
    expect(latest!.settings.deleteDestination).toBe("fylura_trash");
    expect(latest!.persistedSettings.deleteDestination).toBe("fylura_trash");
  });

  it("does not expose a queued delete destination while the first settings read is unresolved or failed", async () => {
    const gate = deferred<void>();
    settingsMocks.getSettings.mockImplementation(async () => {
      await gate.promise;
      throw new Error("load_failed");
    });
    root = createRoot(document.createElement("div"));
    await act(async () => {
      root?.render(createElement(SettingsHarness, { onState: (state) => { latest = state; } }));
    });
    let saving!: ReturnType<NonNullable<typeof latest>["updateSettings"]>;
    act(() => {
      saving = latest!.updateSettings({ deleteDestination: "system_trash" });
    });
    const whileLoading = latest!.settings.deleteDestination;
    await act(async () => {
      gate.resolve();
      await expect(saving).resolves.toEqual(DEFAULT_APP_SETTINGS);
    });
    expect(whileLoading).toBe("fylura_trash");
    expect(latest!.settings.deleteDestination).toBe("fylura_trash");
    expect(settingsMocks.saveSettings).not.toHaveBeenCalled();
  });

  it("does not let a delayed initial load overwrite a user intent", async () => {
    const loaded = deferred<ReturnType<typeof versionedSettings>>();
    settingsMocks.getSettings.mockReturnValue(loaded.promise);
    const container = document.createElement("div");
    root = createRoot(container);
    await act(async () => {
      root?.render(createElement(SettingsHarness, { onState: (state) => { latest = state; } }));
    });

    expect(latest?.isLoadingSettings).toBe(true);
    await act(async () => {
      const saving = latest?.updateSettings({ searchHotkey: "Ctrl+Shift+P" });
      expect(settingsMocks.saveSettings).not.toHaveBeenCalled();

      loaded.resolve({
        settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Alt+K" },
        revision: 7
      });
      settingsMocks.saveSettings.mockResolvedValue({
        settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Ctrl+Shift+P" },
        revision: 8
      });
      await saving;
    });

    expect(settingsMocks.saveSettings).toHaveBeenCalledWith({
      settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Ctrl+Shift+P" },
      expectedRevision: 7
    });
    expect(latest?.settings.searchHotkey).toBe("Ctrl+Shift+P");
  });

  it("preserves the first-run scan scope across delayed load and a CAS conflict", async () => {
    const loaded = deferred<ReturnType<typeof versionedSettings>>();
    const selectedRoot = createScanRootSetting(
      "C:/OwnerQualification/fixture",
      "2026-10-08T00:00:00.000Z"
    );
    const newerSettings = {
      ...DEFAULT_APP_SETTINGS,
      backgroundIndexOnStartup: false
    };
    settingsMocks.getSettings.mockReturnValue(loaded.promise);
    settingsMocks.saveSettings
      .mockRejectedValueOnce(new Error("settings_revision_conflict"))
      .mockResolvedValueOnce({
        settings: { ...newerSettings, defaultScanFolders: [selectedRoot] },
        revision: 9
      });
    const container = document.createElement("div");
    root = createRoot(container);
    act(() => root?.render(createElement(SettingsHarness, { onState: (state) => { latest = state; } })));
    await flushPromises();

    expect(latest?.isLoadingSettings).toBe(true);
    expect(settingsMocks.getSettings).toHaveBeenCalledOnce();
    const saving = latest?.updateSettings({ defaultScanFolders: [selectedRoot] });
    expect(settingsMocks.saveSettings).not.toHaveBeenCalled();
    settingsMocks.getSettings.mockResolvedValueOnce({ settings: newerSettings, revision: 8 });

    loaded.resolve({ settings: DEFAULT_APP_SETTINGS, revision: 7 });
    await saving;
    await flushPromises();

    expect(settingsMocks.saveSettings).toHaveBeenNthCalledWith(1, {
      settings: { ...DEFAULT_APP_SETTINGS, defaultScanFolders: [selectedRoot] },
      expectedRevision: 7
    });
    expect(settingsMocks.saveSettings).toHaveBeenNthCalledWith(2, {
      settings: { ...newerSettings, defaultScanFolders: [selectedRoot] },
      expectedRevision: 8
    });
    expect(latest?.settings.defaultScanFolders).toEqual([selectedRoot]);
    expect(latest?.settings.backgroundIndexOnStartup).toBe(false);
  });

  it("keeps runtime settings at the persisted revision until a save succeeds", async () => {
    settingsMocks.getSettings.mockResolvedValue({ settings: DEFAULT_APP_SETTINGS, revision: 4 });
    const saved = deferred<ReturnType<typeof versionedSettings>>();
    settingsMocks.saveSettings.mockReturnValue(saved.promise);
    const container = document.createElement("div");
    root = createRoot(container);
    act(() => root?.render(createElement(SettingsHarness, { onState: (state) => { latest = state; } })));
    await flushPromises();

    const selectedRoot = createScanRootSetting("C:/OwnerQualification/fixture", "2026-10-10T00:00:00.000Z");
    let saving: Promise<unknown> | undefined;
    act(() => {
      saving = latest?.updateSettingsWithResult({ defaultScanFolders: [selectedRoot] });
    });
    await flushPromises();

    expect(latest?.settings.defaultScanFolders).toEqual([selectedRoot]);
    expect(latest?.persistedSettings.defaultScanFolders).toEqual([]);

    saved.resolve({ settings: { ...DEFAULT_APP_SETTINGS, defaultScanFolders: [selectedRoot] }, revision: 5 });
    await saving;
    await flushPromises();

    expect(latest?.persistedSettings.defaultScanFolders).toEqual([selectedRoot]);
  });

  it("does not expose an unpersisted root to runtime consumers after a failed save", async () => {
    settingsMocks.getSettings.mockResolvedValue({ settings: DEFAULT_APP_SETTINGS, revision: 4 });
    settingsMocks.saveSettings.mockRejectedValue(new Error("settings_save_failure:watcher_runtime_failure"));
    const container = document.createElement("div");
    root = createRoot(container);
    act(() => root?.render(createElement(SettingsHarness, { onState: (state) => { latest = state; } })));
    await flushPromises();

    const selectedRoot = createScanRootSetting("C:/OwnerQualification/fixture", "2026-10-10T00:00:00.000Z");
    let persisted = true;
    await act(async () => {
      persisted = (await latest?.updateSettingsWithResult({ defaultScanFolders: [selectedRoot] }))?.persisted ?? true;
    });

    expect(persisted).toBe(false);
    expect(latest?.settings.defaultScanFolders).toEqual([]);
    expect(latest?.persistedSettings.defaultScanFolders).toEqual([]);
  });

  it("serializes fast partial updates against the latest persisted revision", async () => {
    settingsMocks.getSettings.mockResolvedValue({
      settings: DEFAULT_APP_SETTINGS,
      revision: 10
    });
    settingsMocks.saveSettings
      .mockResolvedValueOnce({
        settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Ctrl+J" },
        revision: 11
      })
      .mockResolvedValueOnce({
        settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Ctrl+J", restoreRetentionDays: 90 },
        revision: 12
      });
    const container = document.createElement("div");
    root = createRoot(container);
    root.render(createElement(SettingsHarness, { onState: (state) => { latest = state; } }));
    await flushPromises();

    const first = latest?.updateSettings({ searchHotkey: "Ctrl+J" });
    const second = latest?.updateSettings({ restoreRetentionDays: 90 });
    await Promise.all([first, second]);
    await flushPromises();

    expect(settingsMocks.saveSettings).toHaveBeenNthCalledWith(1, {
      settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Ctrl+J" },
      expectedRevision: 10
    });
    expect(settingsMocks.saveSettings).toHaveBeenNthCalledWith(2, {
      settings: { ...DEFAULT_APP_SETTINGS, searchHotkey: "Ctrl+J", restoreRetentionDays: 90 },
      expectedRevision: 11
    });
    expect(latest?.settings.restoreRetentionDays).toBe(90);
  });

  it("does not refetch persisted settings when the mounted language changes", async () => {
    settingsMocks.getSettings.mockResolvedValue({
      settings: DEFAULT_APP_SETTINGS,
      revision: 12
    });
    const container = document.createElement("div");
    root = createRoot(container);
    act(() => root?.render(createElement(SettingsHarness, { language: "en", onState: (state) => { latest = state; } })));
    await flushPromises();
    expect(settingsMocks.getSettings).toHaveBeenCalledTimes(1);

    act(() => root?.render(createElement(SettingsHarness, { language: "zh", onState: (state) => { latest = state; } })));
    await flushPromises();
    expect(settingsMocks.getSettings).toHaveBeenCalledTimes(1);
  });
});

function SettingsHarness({ language = "en", onState }: { language?: string; onState: (state: ReturnType<typeof useAppSettings>) => void }) {
  const state = useAppSettings({
    isDatabaseReady: true,
    onError: settingsMocks.onError,
    formatLoadError: () => `${language} load failed`
  });
  onState(state);
  return null;
}

function versionedSettings() {
  return {
    settings: DEFAULT_APP_SETTINGS,
    revision: 0
  };
}

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  const promise = new Promise<T>((resolvePromise) => {
    resolve = resolvePromise;
  });
  return { promise, resolve };
}

async function flushPromises() {
  await Promise.resolve();
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
  await Promise.resolve();
  await Promise.resolve();
}
