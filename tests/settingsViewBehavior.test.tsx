// @vitest-environment happy-dom

import { act, StrictMode } from "react";
import { tauriApi } from "../src/api/tauriApi";
import { renderToStaticMarkup } from "react-dom/server";
import { GlobalSearchSettingsSection, type GlobalSearchSettingsSectionProps } from "../src/views/settings/sections/GlobalSearchSettingsSection";
import { makeTranslator } from "../src/i18n";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AICustomProviderProfile, AIProviderPreset, AISettings, FileLibraryDetail } from "../src/types/domain";
import { requestSettingsSection } from "../src/components/spotlight/commandRegistry";
import { AI_SETTINGS_MODE_REQUEST_KEY } from "../src/views/settings/settingsNavigation";
import { canAutoRefreshModels } from "../src/views/settings/components/AIModelCatalog";
import { useFileLibraryInspectorStore, useFileLibrarySelectionStore } from "../src/store/useFileLibraryV2Store";

const mocks = vi.hoisted(() => ({
  getAISettings: vi.fn(),
  getRuntimeCapabilities: vi.fn(),
  listAIProviderPresets: vi.fn(),
  listAIModels: vi.fn(),
  saveAISettings: vi.fn(),
  refreshManagedViews: vi.fn(async () => undefined),
  publishAIProcessingMode: vi.fn(),
  getGlobalHotkeyStatus: vi.fn(),
  testAIProviderConnection: vi.fn(),
  debugAIClassificationOnce: vi.fn(),
  getFileLibraryDetail: vi.fn(),
  updateSettings: vi.fn(),
  scanPath: vi.fn(),
  enqueueRoot: vi.fn(),
  setGlobalHotkeyError: vi.fn(),
  getGlobalIndexStatus: vi.fn(),
  listGlobalIndexSources: vi.fn(),
  listManagedScopes: vi.fn(),
  getAiManagementStatus: vi.fn(),
  runtimeState: {
    status: "ready" as const,
    settings: { enabled: true, provider: "openai_compatible" as const }
  }
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

vi.mock("../src/api/tauriApi", () => ({
  tauriApi: {
    globalIndexCoverage: vi.fn(async () => ({ snapshot: { policy: { version: 1, revision: 1, mode: "smart_lean", rules: [] }, sources: [] }, preview: null })),
    getAISettings: mocks.getAISettings,
    getRuntimeCapabilities: mocks.getRuntimeCapabilities,
    listAIProviderPresets: mocks.listAIProviderPresets,
    listAIModels: mocks.listAIModels,
    saveAISettings: mocks.saveAISettings,
    getGlobalHotkeyStatus: mocks.getGlobalHotkeyStatus,
    getGlobalIndexStatus: mocks.getGlobalIndexStatus,
    listGlobalIndexSources: mocks.listGlobalIndexSources,
    listManagedScopes: mocks.listManagedScopes,
    getAiManagementStatus: mocks.getAiManagementStatus,
    testAIProviderConnection: mocks.testAIProviderConnection,
    debugAIClassificationOnce: mocks.debugAIClassificationOnce,
    getFileLibraryDetail: mocks.getFileLibraryDetail
  }
}));

vi.mock("../src/contexts/AppContexts", async () => {
  const { makeTranslator } = await import("../src/i18n");
  const saved = vi.fn(async () => true);
  return {
    useI18nContext: () => ({
      language: "en",
      setLanguage: vi.fn(),
      t: makeTranslator("en")
    }),
    useNavigationContext: () => ({
      theme: "light",
      setView: vi.fn(),
      onError: vi.fn()
    }),
    useCommandContext: () => ({
      platform: "browser",
      commandInputRef: { current: null },
      isCommandOpen: false,
      setIsCommandOpen: vi.fn(),
      hotkeyLabel: "Ctrl+K",
      isSearchMode: false,
    }),
    useThemeContext: () => ({
      theme: "light",
      setTheme: vi.fn(),
      effectiveTheme: "light"
    }),
    useWindowContext: () => ({
      closeBehavior: "ask",
      setCloseBehavior: saved,
      isWindows: false,
      isCloseChoiceOpen: false,
      onCancelCloseChoice: vi.fn(),
      handleWindowAction: vi.fn(),
      requestClose: vi.fn(),
      resolveCloseChoice: vi.fn()
    }),
    useSettingsContext: () => ({
      settings: {
        folderNamingLanguage: "en",
        defaultScanFolders: [],
        restoreRetentionDays: 30,
        launchAtLogin: false,
        backgroundIndexOnStartup: false,
        searchHotkey: "CmdOrCtrl+K",
        searchScopeMode: "all",
        customSearchRoots: [],
        organizeRootMode: "current_folder",
        organizeRootPath: undefined,
        useLegacyBuiltinClassificationRules: false,
        useLearnedRulesAsAutoRules: false
      },
      updateSettings: mocks.updateSettings,
      setFolderNamingLanguage: saved,
      setDefaultScanFolders: saved,
      setRestoreRetentionDays: saved,
      setLaunchAtLogin: saved,
      setBackgroundIndexOnStartup: saved,
      setSearchHotkey: saved,
      setSearchScopeMode: saved,
      setCustomSearchRoots: saved,
      setOrganizeRootMode: saved,
      setOrganizeRootPath: saved
    })
  };
});

vi.mock("../src/store/useScanManagerStore", () => ({
  useScanManagerStore: (selector: (state: { scanPath: typeof mocks.scanPath }) => unknown) => selector({ scanPath: mocks.scanPath })
}));

vi.mock("../src/store/useBackgroundIndexerStore", () => ({
  useBackgroundIndexerStore: (selector: (state: {
    pendingRoots: string[];
    currentRoot: string | null;
    isBackgroundIndexing: boolean;
    failedRoots: Array<{ path: string; message: string }>;
    completedRoots: string[];
    enqueueRoot: typeof mocks.enqueueRoot;
  }) => unknown) => selector({
    pendingRoots: [],
    currentRoot: null,
    isBackgroundIndexing: false,
    failedRoots: [],
    completedRoots: [],
    enqueueRoot: mocks.enqueueRoot
  })
}));

vi.mock("../src/store/useAppStore", () => ({
  useAppStore: (selector: (state: { globalHotkeyError: string; setGlobalHotkeyError: typeof mocks.setGlobalHotkeyError }) => unknown) => selector({
    globalHotkeyError: "",
    setGlobalHotkeyError: mocks.setGlobalHotkeyError
  })
}));

vi.mock("../src/store/managedScope", () => ({ refreshManagedViews: mocks.refreshManagedViews }));
vi.mock("../src/store/useAIProcessingModeStore", () => ({
  useAIProcessingModeStore: (selector: (state: { status: "ready"; settings: { enabled: boolean; provider: "openai_compatible" }; publish: typeof mocks.publishAIProcessingMode }) => unknown) => selector({
    status: mocks.runtimeState.status,
    settings: mocks.runtimeState.settings,
    publish: mocks.publishAIProcessingMode
  })
}));

import { SettingsView } from "../src/views/settings/SettingsView";

const secret = ["dynamic", "qa", "sentinel", Math.random().toString(36).slice(2)].join("-");

const cloudPreset: AIProviderPreset = {
  id: "deepseek",
  label: "DeepSeek",
  providerKind: "openai_compatible",
  defaultBaseUrl: "https://api.deepseek.com",
  defaultChatPath: "/chat/completions",
  defaultModel: "deepseek-chat",
  supportsResponseFormat: true,
  supportsThinking: true,
  supportsReasoningEffort: false
};

const customPreset: AIProviderPreset = {
  ...cloudPreset,
  id: "custom_openai_compatible",
  label: "Custom",
  defaultBaseUrl: "https://custom.example",
  defaultModel: "custom-model"
};

const localPreset: AIProviderPreset = {
  ...cloudPreset,
  id: "ollama",
  label: "Ollama",
  providerKind: "ollama",
  defaultBaseUrl: "http://127.0.0.1:11434",
  defaultChatPath: "/api/chat",
  defaultModel: "qwen3",
  supportsResponseFormat: false,
  supportsThinking: false
};

function initialAISettings(): AISettings {
  return {
    enabled: true,
    provider: "openai_compatible",
    preset: "deepseek",
    baseUrl: "https://api.deepseek.com/custom",
    chatPath: "/chat/completions",
    apiKey: "",
    apiKeyAction: "preserve",
    apiKeyConfigured: true,
    model: "preserved-model",
    temperature: 0,
    maxTokens: 1024,
    batchSize: 10,
    classificationConcurrency: 2,
    timeoutSeconds: 120,
    sendFullPath: false,
    sendParentPath: true,
    classificationMode: "ai_first",
    cleanupAiEnabled: true,
    cleanupLocalAiAllowed: false,
    cleanupCloudAiAllowed: false,
    forceJsonOutput: false,
    enableThinking: false,
    reasoningEffort: null,
    extraBodyJson: null
  };
}

function libraryDetail(id: string): FileLibraryDetail {
  return { id, name: id + ".txt", path: "D:/Library/" + id + ".txt" } as FileLibraryDetail;
}

let container: HTMLDivElement;
let root: Root;

async function flushEffects() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

async function changeInput(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  setter?.call(input, value);
  await act(async () => input.dispatchEvent(new Event("input", { bubbles: true })));
}

beforeEach(async () => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  window.localStorage.setItem("zc-developer-mode", "true");
  window.sessionStorage.clear();
  if (!HTMLElement.prototype.scrollIntoView) HTMLElement.prototype.scrollIntoView = () => undefined;
  vi.spyOn(HTMLElement.prototype, "scrollIntoView").mockImplementation(() => undefined);
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((callback) => {
    callback(0);
    return 1;
  });
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => undefined);
  mocks.getAISettings.mockResolvedValue(initialAISettings());
  mocks.getRuntimeCapabilities.mockResolvedValue({
    aiDebugAvailable: true,
    realAIClassificationAvailable: true,
    credentialStoreAvailable: true
  });
  mocks.listAIProviderPresets.mockResolvedValue([cloudPreset, customPreset, localPreset]);
  mocks.listAIModels.mockReset().mockResolvedValue([]);
  mocks.getGlobalHotkeyStatus.mockResolvedValue({ error: null });
  mocks.getGlobalIndexStatus.mockResolvedValue({ platform: "browser", enabled: true, status: "ready", processedEntries: 0, collectionComplete: true, totalEntries: 0, indexedVolumes: 0, readyVolumes: 0, pendingVolumes: 0, lastSyncAt: null, lastError: null });
  mocks.listGlobalIndexSources.mockResolvedValue([]);
  mocks.listManagedScopes.mockResolvedValue([]);
  mocks.getAiManagementStatus.mockResolvedValue({ enabledScopeCount: 0, managedEntryCount: 0, pendingJobCount: 0, runningJobCount: 0, cloudScopeCount: 0, policySummary: "managed_scope_only_cloud_disabled" });
  mocks.getFileLibraryDetail.mockReset();
  useFileLibrarySelectionStore.getState().clear();
  useFileLibraryInspectorStore.getState().clear();
  mocks.updateSettings.mockResolvedValue(true);
  mocks.runtimeState.settings = { enabled: true, provider: "openai_compatible" };
  mocks.publishAIProcessingMode.mockImplementation((settings: { enabled: boolean; provider: "openai_compatible" }) => {
    mocks.runtimeState.settings = settings;
  });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => root.render(<SettingsView />));
  await flushEffects();
  mocks.publishAIProcessingMode.mockClear();
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  window.localStorage.clear();
  window.sessionStorage.clear();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

function aiModeTrigger() {
  return container.querySelector<HTMLButtonElement>('#settings-ai-mode [role="radio"][aria-checked="true"]')!;
}

async function chooseAIMode(label: string) {
  const option = [...container.querySelectorAll<HTMLButtonElement>('#settings-ai-mode [role="radio"]')]
    .find((item) => item.textContent?.includes(label));
  if (!option) throw new Error(`AI mode option not found: ${label}`);
  await act(async () => option.click());
}

async function chooseSettingSelect(id: string, label: string) {
  const trigger = container.querySelector<HTMLButtonElement>(`#${id}-trigger`)!;
  await act(async () => trigger.click());
  const option = [...document.querySelectorAll<HTMLButtonElement>("[data-settings-select-option]")]
    .find((item) => item.textContent?.includes(label));
  if (!option) throw new Error(`Setting option not found: ${label}`);
  await act(async () => option.click());
}

function aiModeValue() {
  return container.querySelector<HTMLElement>('#settings-ai-mode [role="radio"][aria-checked="true"]')?.textContent;
}

describe("settings view behavior", () => {
  it("only automatically refreshes an enabled matching saved provider or loopback Ollama", () => {
    const saved = { ...initialAISettings(), modelsPath: "/models" };
    expect(canAutoRefreshModels(saved, saved)).toBe(true);
    expect(canAutoRefreshModels(saved, null)).toBe(false);
    for (const changed of [
      { enabled: false }, { autoRefreshModels: false }, { apiKey: "draft" }, { apiKeyAction: "clear" },
      { preset: "openai" }, { baseUrl: "https://api.deepseek.com/changed" }, { chatPath: "/other" },
      { modelsPath: "/new" }, { activeCustomProfileId: "other-profile" }
    ] as Partial<AISettings>[]) {
      expect(canAutoRefreshModels({ ...saved, ...changed }, saved)).toBe(false);
    }
    expect(canAutoRefreshModels(saved, { ...saved, autoRefreshModels: false })).toBe(false);
    expect(canAutoRefreshModels(saved, { ...saved, apiKeyConfigured: false })).toBe(false);
    const local: AISettings = {
      ...saved, preset: "ollama", provider: "ollama", baseUrl: "http://localhost:11434",
      modelsPath: "/api/tags", apiKeyConfigured: false
    };
    expect(canAutoRefreshModels(local, local)).toBe(true);
    const remote = { ...local, baseUrl: "https://localhost.other.example" };
    expect(canAutoRefreshModels(remote, remote)).toBe(false);
  });

  it("refreshes only on entering AI settings, preserves the saved model, and lets the keyboard select a returned model", async () => {
    await act(async () => root.render(null));
    const saved = { ...initialAISettings(), modelsPath: "/models" };
    mocks.getAISettings.mockResolvedValue(saved);
    mocks.listAIModels.mockResolvedValue([
      { id: "current-model", discovered: true }, { id: "current-model", discovered: true },
      { id: "deepseek-chat", discovered: false }
    ]);
    await act(async () => root.render(<StrictMode><SettingsView /></StrictMode>));
    await flushEffects();
    expect(mocks.listAIModels).not.toHaveBeenCalled();
    await act(async () => requestSettingsSection("settings-ai"));
    await flushEffects();
    expect(mocks.listAIModels).toHaveBeenCalledTimes(1);
    expect(mocks.listAIModels).toHaveBeenCalledWith(saved, true);
    expect(container.textContent).toContain("provider returned 1");
    const input = container.querySelector<HTMLInputElement>("#settings-ai-model")!;
    expect(input.value).toBe("preserved-model");
    expect(container.querySelector("[data-ai-unsaved-draft]")).toBeNull();
    expect(container.querySelectorAll("#settings-ai-model-options option[value=current-model]")).toHaveLength(1);
    const trigger = container.querySelector<HTMLButtonElement>("#settings-ai-model-options-trigger")!;
    await act(async () => trigger.focus());
    for (const key of ["Enter", "ArrowDown", "Enter"]) {
      await act(async () => trigger.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })));
    }
    expect(document.activeElement).toBe(trigger);
    expect(input.value).toBe("current-model");
    await act(async () => requestSettingsSection("settings-general"));
    await act(async () => requestSettingsSection("settings-ai"));
    await flushEffects();
    expect(mocks.listAIModels).toHaveBeenCalledTimes(1);
    expect(mocks.saveAISettings).not.toHaveBeenCalled();
  });

  it("ignores late responses after changing presets and supports manual retry after an opted-out refresh", async () => {
    await act(async () => root.render(null));
    mocks.getAISettings.mockResolvedValue({ ...initialAISettings(), modelsPath: "/models", autoRefreshModels: false });
    const openAI: AIProviderPreset = {
      ...cloudPreset, id: "openai", label: "OpenAI", defaultBaseUrl: "https://api.openai.com/v1",
      defaultModel: "gpt-6-luna", modelsPath: "/models"
    };
    mocks.listAIProviderPresets.mockResolvedValue([cloudPreset, openAI, customPreset, localPreset]);
    await act(async () => root.render(<SettingsView />));
    await act(async () => requestSettingsSection("settings-ai"));
    await flushEffects();
    expect(mocks.listAIModels).not.toHaveBeenCalled();
    let resolveOld!: (models: Array<{ id: string; discovered: boolean }>) => void;
    mocks.listAIModels.mockReturnValueOnce(new Promise((resolve) => { resolveOld = resolve; }));
    const refresh = container.querySelector<HTMLButtonElement>("#settings-ai-refresh-models")!;
    await act(async () => refresh.click());
    expect(refresh.disabled).toBe(true);
    await chooseSettingSelect("settings-ai-provider", "OpenAI");
    expect(container.querySelector("#settings-ai-provider-trigger")?.textContent).toBe("OpenAI");
    const model = container.querySelector<HTMLInputElement>("#settings-ai-model")!;
    expect(model.value).toBe("gpt-6-luna");
    await changeInput(model, "custom-model");
    await act(async () => resolveOld([{ id: "old-provider-model", discovered: true }]));
    expect(container.textContent).not.toContain("old-provider-model");
    expect(refresh.disabled).toBe(false);
    mocks.listAIModels.mockRejectedValueOnce(new Error("secret-server-content"));
    await act(async () => refresh.click());
    expect(container.textContent).toContain("Couldn’t refresh models");
    expect(container.textContent).not.toContain("secret-server-content");
    expect(model.value).toBe("custom-model");
    mocks.listAIModels.mockResolvedValueOnce([{ id: "new-provider-model", discovered: true }]);
    await act(async () => refresh.click());
    expect(mocks.listAIModels).toHaveBeenLastCalledWith(expect.objectContaining({ preset: "openai" }), false);
    expect(container.textContent).toContain("new-provider-model");
    expect(model.value).toBe("custom-model");
  });

  it("tracks the automatic refresh switch as a persisted AI preference", async () => {
    await act(async () => requestSettingsSection("settings-ai"));
    const toggle = container.querySelector<HTMLButtonElement>("#settings-ai-auto-refresh-models")!;
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    await act(async () => toggle.click());
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(container.querySelector("[data-ai-unsaved-draft]")).not.toBeNull();
    mocks.saveAISettings.mockResolvedValueOnce({ ...initialAISettings(), autoRefreshModels: false });
    mocks.getAISettings.mockResolvedValueOnce({ ...initialAISettings(), autoRefreshModels: false });
    const save = container.querySelector<HTMLButtonElement>("[data-ai-save-bar] button")!;
    await act(async () => save.click());
    expect(mocks.saveAISettings).toHaveBeenCalledWith(expect.objectContaining({ autoRefreshModels: false }));
    expect(mocks.refreshManagedViews).toHaveBeenCalledTimes(1);
    expect(mocks.listAIModels).not.toHaveBeenCalled();
  });

  it.each([
    ["local", "cleanupLocalAiAllowed", "cleanupCloudAiAllowed"],
    ["cloud", "cleanupCloudAiAllowed", "cleanupLocalAiAllowed"]
  ] as const)("saves and revokes only the %s Cleanup consent without another edit", async (mode, permission, other) => {
    await act(async () => requestSettingsSection("settings-ai"));
    const toggle = container.querySelector<HTMLInputElement>(`#settings-ai-cleanup-${mode}-consent`)!;
    const save = container.querySelector<HTMLButtonElement>("[data-ai-save-bar] button")!;
    expect(toggle.checked).toBe(false);
    expect(save.disabled).toBe(true);
    for (const allowed of [true, false]) {
      const saved = { ...initialAISettings(), [permission]: allowed };
      await act(async () => toggle.click());
      expect(toggle.checked).toBe(allowed);
      expect(save.disabled).toBe(false);
      expect(container.querySelector("[data-ai-unsaved-draft]")).not.toBeNull();
      mocks.saveAISettings.mockResolvedValueOnce(saved);
      mocks.getAISettings.mockResolvedValueOnce(saved);
      await act(async () => save.click());
      expect(mocks.saveAISettings).toHaveBeenLastCalledWith(expect.objectContaining({
        [permission]: allowed, [other]: false, cleanupAiEnabled: true, apiKeyAction: "preserve"
      }));
      expect(toggle.checked).toBe(allowed);
      expect(save.disabled).toBe(true);
      expect(container.querySelector("[data-ai-unsaved-draft]")).toBeNull();
    }
    expect(mocks.saveAISettings).toHaveBeenCalledTimes(2);
    expect(mocks.refreshManagedViews).toHaveBeenCalledTimes(2);
  });

  it("focuses the AI mode when a pending provider link opens with AI off", async () => {
    await act(async () => root.render(null));
    mocks.getAISettings.mockResolvedValue({ ...initialAISettings(), enabled: false });
    requestSettingsSection("settings-ai-provider");
    await act(async () => root.render(<StrictMode><SettingsView /></StrictMode>));
    await flushEffects();

    expect(container.querySelector("#settings-ai-provider:disabled")).toBeTruthy();
    expect(document.activeElement).toBe(container.querySelector('#settings-ai-mode [aria-checked="true"]'));
    expect(container.querySelector("[data-settings-search-input]")?.hasAttribute("aria-expanded")).toBe(false);
  });

  it.each([
    ["local", "Using a local model"],
    ["cloud", "Using cloud AI"]
  ] as const)("consumes onboarding's %s mode request in the existing Settings controls", async (mode, label) => {
    await act(async () => root.render(null));
    window.sessionStorage.setItem(AI_SETTINGS_MODE_REQUEST_KEY, mode);
    await act(async () => root.render(<SettingsView />));
    await flushEffects();

    expect(aiModeValue()).toBe(label);
    expect(window.sessionStorage.getItem(AI_SETTINGS_MODE_REQUEST_KEY)).toBeNull();
  });

  it("uses the explicit-single V2 selection and matching Inspector detail for the AI debug target", async () => {
    mocks.getFileLibraryDetail.mockResolvedValue(libraryDetail("settings-file"));
    await act(async () => useFileLibrarySelectionStore.getState().setExplicit(["settings-file"], "settings-file", -1));
    await flushEffects();

    expect(mocks.getFileLibraryDetail).toHaveBeenCalledTimes(1);
    expect(mocks.getFileLibraryDetail).toHaveBeenCalledWith("settings-file");

    const debugSummary = [...container.querySelectorAll<HTMLElement>("summary")]
      .find((summary) => summary.textContent?.includes("Debug one file's AI response"));
    await act(async () => debugSummary?.click());
    expect(container.textContent).toContain("settings-file.txt");

    const useSelectedFile = [...container.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Use selected file");
    await act(async () => useSelectedFile?.click());
    expect(container.querySelector<HTMLInputElement>("#settings-ai-debug-target")?.value).toBe("settings-file");
  });

  it("keeps multi-selection and Inspector failures fail-closed without legacy fallback or retry", async () => {
    await act(async () => useFileLibraryInspectorStore.setState({
      selectedId: "legacy-file",
      detail: libraryDetail("legacy-file"),
      isLoading: false,
      error: null
    }));
    await act(async () => useFileLibrarySelectionStore.getState().setExplicit(["settings-a", "settings-b"], "settings-a", 0));
    await flushEffects();

    expect(mocks.getFileLibraryDetail).not.toHaveBeenCalled();
    const debugSummary = [...container.querySelectorAll<HTMLElement>("summary")]
      .find((summary) => summary.textContent?.includes("Debug one file's AI response"));
    await act(async () => debugSummary?.click());
    expect(container.textContent).not.toContain("legacy-file.txt");

    mocks.getFileLibraryDetail.mockRejectedValue(new Error("detail_failed"));
    await act(async () => useFileLibrarySelectionStore.getState().setExplicit(["failed-file"], "failed-file", -1));
    await flushEffects();
    await flushEffects();
    expect(mocks.getFileLibraryDetail).toHaveBeenCalledTimes(1);
    expect(container.textContent).not.toContain("failed-file.txt");
  });

  it("hides AI debug when the runtime denies it even if developer mode is enabled", async () => {
    await act(async () => root.render(null));
    mocks.getRuntimeCapabilities.mockResolvedValue({
      aiDebugAvailable: false,
      realAIClassificationAvailable: true,
      credentialStoreAvailable: true
    });
    await act(async () => root.render(<SettingsView />));
    await flushEffects();

    expect(container.textContent).not.toContain("Debug one file's AI response");
    expect(container.textContent).toContain("Test connection");
    expect(container.querySelector("#settings-ai-api-key")).not.toBeNull();
  });

  it("keeps credential and connection controls available when developer mode is disabled", async () => {
    await act(async () => root.render(null));
    window.localStorage.setItem("zc-developer-mode", "false");
    mocks.getRuntimeCapabilities.mockResolvedValue({
      aiDebugAvailable: false,
      realAIClassificationAvailable: true,
      credentialStoreAvailable: true
    });
    await act(async () => root.render(<SettingsView />));
    await flushEffects();

    expect(container.textContent).not.toContain("Debug one file's AI response");
    expect(container.textContent).toContain("Advanced settings");
    expect(container.textContent).toContain("Test connection");
    expect(container.querySelector("#settings-ai-api-key")).not.toBeNull();
    expect(container.querySelector("#settings-ai-base-url")).not.toBeNull();
    expect(container.querySelector("#settings-ai-model")).not.toBeNull();
    expect(container.querySelector("#settings-ai-batch-size")).toBeNull();
  });

  it("keeps runtime Off while a Cloud draft is unsaved, then publishes Cloud only after success", async () => {
    await act(async () => root.render(null));
    mocks.runtimeState.settings = { enabled: false, provider: "openai_compatible" };
    mocks.getAISettings.mockResolvedValue({ ...initialAISettings(), enabled: false });
    await act(async () => root.render(<SettingsView />));
    await flushEffects();
    await act(async () => requestSettingsSection("settings-ai"));
    mocks.publishAIProcessingMode.mockClear();

    await chooseAIMode("Using cloud AI");
    expect(container.querySelector("[data-ai-save-bar]")?.textContent).toContain("Current active AI mode: AI is off");
    expect(container.querySelector("[data-ai-save-bar]")?.textContent).toContain("Unsaved draft mode: Using cloud AI");
    expect(mocks.publishAIProcessingMode).not.toHaveBeenCalled();

    mocks.saveAISettings.mockImplementation(async (next: AISettings) => next);
    mocks.getAISettings.mockResolvedValue({ ...initialAISettings(), enabled: true });
    const save = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Save AI settings")!;
    await act(async () => save.click());
    await flushEffects();
    expect(mocks.publishAIProcessingMode).toHaveBeenCalledWith({ enabled: true, provider: "openai_compatible" });
    expect(container.querySelector("[data-ai-save-bar]")?.textContent).toContain("Current active AI mode: Using cloud AI");
    expect(container.querySelector("[data-ai-unsaved-draft]")).toBeNull();
  });

  it("starts every normal entry at General with a zeroed Settings scroll owner", async () => {
    const oldScrollOwner = container.querySelector<HTMLElement>("[data-settings-scroll-container]")!;
    oldScrollOwner.scrollTop = 640;
    await act(async () => root.render(null));
    await act(async () => root.render(<SettingsView />));
    await flushEffects();
    const scrollOwner = container.querySelector<HTMLElement>("[data-settings-scroll-container]")!;
    expect(scrollOwner.scrollTop).toBe(0);
    expect(container.querySelector('[data-settings-section="settings-general"]')?.getAttribute("aria-current")).toBe("location");
    expect(container.querySelectorAll("[data-settings-scroll-container]")).toHaveLength(1);
  });

  it("finds Copy in the grouped shortcuts and focuses its edit button without recording", async () => {
    const input = container.querySelector<HTMLInputElement>("[data-settings-search-input]")!;
    for (const query of ["Copy shortcut", "Ctrl+C", "Copy"]) {
      await changeInput(input, query);
      expect(container.querySelector('[data-settings-search-target="settings-search-copyShortcut"]')).toBeTruthy();
    }
    const result = container.querySelector<HTMLButtonElement>('[data-settings-search-target="settings-search-copyShortcut"]');
    expect(result?.dataset.settingsSearchResult).toBe("settings-search");
    const frames: FrameRequestCallback[] = [];
    vi.mocked(window.requestAnimationFrame).mockImplementation(callback => frames.push(callback));
    await act(async () => result!.click());
    await act(async () => frames.splice(0).forEach(callback => callback(0)));
    expect(input.value).toBe("");
    expect(container.querySelector('[data-settings-section="settings-search"]')?.getAttribute("aria-current")).toBe("location");
    expect(document.activeElement?.id).toBe("settings-search-copyShortcut");
    expect(document.activeElement?.getAttribute("aria-pressed")).toBe("false");
  });

  it("keeps the expanded wallpaper search result in view after navigation settles", async () => {
    const owner = container.querySelector<HTMLElement>("[data-settings-scroll-container]")!;
    const wallpaper = container.querySelector<HTMLDetailsElement>("#settings-wallpaper")!;
    vi.spyOn(owner, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 640, 400));
    vi.spyOn(wallpaper, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 460, 600, 700));
    await changeInput(container.querySelector<HTMLInputElement>("[data-settings-search-input]")!, "wallpaper");
    const frames: FrameRequestCallback[] = [];
    vi.mocked(window.requestAnimationFrame).mockImplementation(callback => frames.push(callback));
    await act(async () => container.querySelector<HTMLButtonElement>("[data-settings-search-result]")!.click());
    for (let i = 0; i < 3; i++) {
      await act(async () => frames.splice(0).forEach(callback => callback(i)));
    }
    expect(wallpaper.open).toBe(true);
    expect(owner.scrollTop).toBeGreaterThan(0);
  });

  it("keeps direct and pending Spotlight section requests active and focuses the requested heading", async () => {
    await act(async () => requestSettingsSection("settings-ai"));
    expect(container.querySelector('[data-settings-section="settings-ai"]')?.getAttribute("aria-current")).toBe("location");
    expect(document.activeElement).toBe(container.querySelector("#settings-ai-heading"));

    await act(async () => root.render(null));
    requestSettingsSection("settings-privacy");
    await act(async () => root.render(<StrictMode><SettingsView /></StrictMode>));
    await flushEffects();
    expect(container.querySelector('[data-settings-section="settings-ai"]')?.getAttribute("aria-current")).toBe("location");
    expect(document.activeElement).toBe(container.querySelector("#settings-privacy-heading"));
  });

  it("localizes global index privacy errors instead of exposing provider codes", async () => {
    await act(async () => root.render(null));
    mocks.getGlobalIndexStatus.mockResolvedValue({
      platform: "darwin",
      enabled: true,
      status: "permission_required",
      processedEntries: 24,
      collectionComplete: true,
      totalEntries: 24,
      indexedVolumes: 1,
      readyVolumes: 0,
      pendingVolumes: 0,
      lastSyncAt: null,
      lastError: "macos_spotlight_full_disk_access_required"
    });
    await act(async () => root.render(<SettingsView />));
    await flushEffects();

    expect(container.textContent).toContain("Full Disk Access");
    expect(container.textContent).not.toContain("macos_spotlight_full_disk_access_required");
    expect(container.textContent).toContain("Processed");
    expect(container.textContent).toContain("Initial collection complete");
  });

  it.each([
    ["busy", "Busy"],
    ["database_busy", "Database busy"],
    ["service_busy", "Index service busy"],
    ["permission_required", "Permission required"],
    ["offline", "Offline / unavailable"],
    ["recovery_required", "Recovery required"],
    ["error", "Error"]
  ] as const)("shows the typed Global Index %s source state", async (status, label) => {
    await act(async () => root.render(null));
    mocks.getGlobalIndexStatus.mockResolvedValue({
      platform: "windows",
      enabled: true,
      status,
      processedEntries: 0,
      collectionComplete: false,
      totalEntries: 0,
      indexedVolumes: 1,
      readyVolumes: 0,
      pendingVolumes: 0,
      lastSyncAt: null,
      lastError: null
    });
    mocks.listGlobalIndexSources.mockResolvedValue([{
      volume: {
        id: "busy-test-volume",
        platform: "windows",
        stableVolumeId: "busy-test-volume",
        displayName: "Test NTFS volume",
        mountPath: "T:\\",
        filesystemType: "NTFS",
        driveKind: "fixed",
        enabled: true,
        scopeAuthorizationState: "authorized",
        provider: "windows_mft_usn",
        indexStatus: status,
        lastError: null,
        journalId: null,
        journalCursor: null,
        lastFullIndexAt: 1,
        lastIncrementalSyncAt: null,
        entryCount: 0,
        createdAt: 1,
        updatedAt: 1
      },
      canPause: false,
      canRebuild: true,
      technicalDetail: null
    }]);
    vi.mocked(tauriApi.globalIndexCoverage).mockClear();
    await act(async () => root.render(<SettingsView />));
    await flushEffects();

    expect(tauriApi.globalIndexCoverage).toHaveBeenCalledExactlyOnceWith({ action: "read" });
    expect(container.textContent).toContain(label);
  });

  it("localizes a typed SQLite busy load failure instead of presenting it as an empty index", async () => {
    await act(async () => root.render(null));
    vi.mocked(tauriApi.globalIndexCoverage).mockClear();
    mocks.getGlobalIndexStatus.mockRejectedValue(new Error("global_index_database_busy"));
    await act(async () => root.render(<SettingsView />));
    await flushEffects();

    expect(tauriApi.globalIndexCoverage).toHaveBeenCalledExactlyOnceWith({ action: "read" });
    expect(container.textContent).toContain("index database is busy");
    expect(container.textContent).not.toContain("global_index_database_busy");
    expect(container.textContent).not.toContain("No index sources are available yet");
  });

  it("disables AI-dependent controls while off and restores preserved configuration when re-enabled", async () => {
    await act(async () => requestSettingsSection("settings-ai"));
    const apiKey = container.querySelector<HTMLInputElement>("#settings-ai-api-key")!;
    const baseUrl = container.querySelector<HTMLInputElement>("#settings-ai-base-url")!;
    const model = container.querySelector<HTMLInputElement>("#settings-ai-model")!;

    await chooseAIMode("AI is off");

    expect(aiModeTrigger().disabled).toBe(false);
    expect(container.querySelector<HTMLInputElement>("#settings-ai-cleanup")?.disabled).toBe(true);
    expect(container.querySelector<HTMLSelectElement>("#settings-ai-provider")?.disabled).toBe(true);
    expect(container.querySelector<HTMLButtonElement>("#settings-ai-classification-preset-trigger")?.disabled).toBe(true);
    expect(baseUrl.disabled).toBe(true);
    expect(apiKey.disabled).toBe(true);
    expect(model.disabled).toBe(true);
    expect(baseUrl.value).toBe("https://api.deepseek.com/custom");
    expect(apiKey.value).toBe("");
    expect(model.value).toBe("preserved-model");
    expect(container.textContent).toContain("Existing provider and request settings are preserved");
    expect(container.querySelector<HTMLButtonElement>("button[type='button']:not([data-settings-secret-toggle])")?.disabled).toBe(false);

    const save = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Save AI settings")!;
    expect(save.disabled).toBe(false);

    await chooseAIMode("Using cloud AI");
    expect(container.querySelector<HTMLInputElement>("#settings-ai-cleanup")?.disabled).toBe(false);
    expect(baseUrl.value).toBe("https://api.deepseek.com/custom");
    expect(apiKey.value).toBe("");
    expect(model.value).toBe("preserved-model");
  });

  it("clears unsaved API keys when their provider source changes and leaves saved keys clearable", async () => {
    const provider = container.querySelector<HTMLSelectElement>("#settings-ai-provider")!;
    const apiKey = container.querySelector<HTMLInputElement>("#settings-ai-api-key")!;
    expect(apiKey.value).toBe("");
    await changeInput(apiKey, secret);
    provider.value = "custom";
    await act(async () => provider.dispatchEvent(new Event("change", { bubbles: true })));
    expect(container.querySelector<HTMLInputElement>("#settings-ai-api-key")?.value).toBe("");
    expect([...container.querySelectorAll("button")].some((button) => button.textContent === "Clear saved API key")).toBe(true);
    expect(container.textContent).toContain("The provider, profile, or service address changed.");

    const baseUrl = container.querySelector<HTMLInputElement>("#settings-ai-base-url")!;
    await changeInput(container.querySelector<HTMLInputElement>("#settings-ai-api-key")!, secret);
    await changeInput(baseUrl, "https://different.example/v1");
    expect(container.querySelector<HTMLInputElement>("#settings-ai-api-key")?.value).toBe("");

    mocks.testAIProviderConnection.mockResolvedValue({ ok: true, message: "ok", model: "custom-model", provider: "openai_compatible", preset: "custom_openai_compatible", elapsedMs: 1 });
    const testConnection = [...container.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Test connection")!;
    await act(async () => testConnection.click());
    expect(mocks.testAIProviderConnection).toHaveBeenCalledWith(expect.objectContaining({
      baseUrl: "https://different.example/v1",
      apiKey: "",
      apiKeyAction: "preserve",
      apiKeyConfigured: false
    }));
  });

  it("keeps a saved custom-profile key independent when switching to a built-in provider", async () => {
    const profile: AICustomProviderProfile = {
      id: "profile-alpha",
      name: "Profile Alpha",
      baseUrl: "https://profile.example/v1",
      chatPath: "/chat/completions",
      modelsPath: "/models",
      model: "profile-model",
      supportsResponseFormat: false,
      supportsThinking: false,
      thinkingParameter: "generic",
      tokenParameter: "max_tokens",
      contentPath: "choices[0].message.content",
      reasoningPath: "choices[0].message.reasoning_content",
      temperatureMin: 0,
      temperatureMax: 2,
      maxOutputTokens: 1024,
      extraBodyJson: null,
      apiKeyConfigured: true
    };
    const saved = {
      ...initialAISettings(),
      preset: "custom_openai_compatible" as const,
      baseUrl: profile.baseUrl,
      activeCustomProfileId: profile.id,
      customProfiles: [profile],
      apiKeyConfigured: true
    };
    mocks.getAISettings.mockResolvedValue(saved);
    await act(async () => root.render(null));
    await act(async () => root.render(<SettingsView />));
    await act(async () => requestSettingsSection("settings-ai"));
    await flushEffects();

    const provider = container.querySelector<HTMLSelectElement>("#settings-ai-provider")!;
    provider.value = "deepseek";
    await act(async () => provider.dispatchEvent(new Event("change", { bubbles: true })));

    expect([...container.querySelectorAll("button")].some((button) => button.textContent === "Clear saved API key")).toBe(false);
    expect(container.textContent).not.toContain("The provider, profile, or service address changed.");

    const savedGlobal = {
      ...saved,
      preset: "deepseek" as const,
      baseUrl: cloudPreset.defaultBaseUrl,
      model: cloudPreset.defaultModel,
      activeCustomProfileId: null,
      apiKeyConfigured: false
    };
    mocks.saveAISettings.mockResolvedValue(savedGlobal);
    mocks.getAISettings.mockResolvedValue(savedGlobal);
    const save = [...container.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Save AI settings")!;
    await act(async () => save.click());
    await flushEffects();

    expect(mocks.saveAISettings).toHaveBeenCalledWith(expect.objectContaining({
      preset: "deepseek",
      activeCustomProfileId: null,
      apiKeyAction: "preserve",
      customProfiles: [expect.objectContaining({ id: profile.id, baseUrl: profile.baseUrl, apiKeyConfigured: true })]
    }));
  });

  it("lets an interrupted key be explicitly cleared without turning on AI", async () => {
    const paused: AISettings = { ...initialAISettings(), enabled: false, apiKeyConfigured: false, credentialRecovery: [null] };
    mocks.getAISettings.mockResolvedValue(paused);
    await act(async () => root.render(null));
    await act(async () => root.render(<SettingsView />));
    await act(async () => requestSettingsSection("settings-ai"));
    await flushEffects();
    expect(container.textContent).toContain("The previous save was interrupted.");
    const field = container.querySelector<HTMLInputElement>("#settings-ai-api-key")!;
    expect(field.value).toBe("");
    expect(field.disabled).toBe(false);
    const button = (label: string) => [...container.querySelectorAll("button")].find((item) => item.textContent === label)!;
    const clear = button("Clear saved API key");
    expect(clear.disabled).toBe(false);
    await act(async () => clear.click());
    mocks.getAISettings.mockResolvedValue({ ...paused, credentialRecovery: [] });
    await act(async () => button("Save AI settings").click());
    await flushEffects();
    expect(mocks.saveAISettings).toHaveBeenCalledWith(expect.objectContaining({ enabled: false, apiKey: "", apiKeyAction: "clear" }));
    expect(container.textContent).not.toContain("The previous save was interrupted.");
    expect(mocks.testAIProviderConnection).not.toHaveBeenCalled();
  });

  it("uses explicit key actions, clears the visible secret, and rejects failed read-back", async () => {
    await act(async () => requestSettingsSection("settings-ai"));
    const apiKey = container.querySelector<HTMLInputElement>("#settings-ai-api-key")!;
    await changeInput(apiKey, secret);
    mocks.saveAISettings.mockImplementation(async (next: AISettings) => ({ ...next, apiKey: "" }));
    mocks.getAISettings.mockResolvedValue({ ...initialAISettings(), apiKeyConfigured: false });

    const save = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Save AI settings")!;
    await act(async () => save.click());
    await flushEffects();

    expect(mocks.saveAISettings).toHaveBeenCalledWith(expect.objectContaining({ apiKey: secret, apiKeyAction: "replace" }));
    expect(container.querySelector<HTMLInputElement>("#settings-ai-api-key")?.value).toBe("");
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Credential read-back verification failed after saving");
    expect(mocks.publishAIProcessingMode).not.toHaveBeenCalled();
  });

  it("retains a failed AI draft, keeps runtime unchanged, and exposes one redacted retryable alert", async () => {
    await act(async () => requestSettingsSection("settings-ai"));
    mocks.saveAISettings.mockRejectedValue(new Error(`backend rejected ${secret}`));
    const apiKey = container.querySelector<HTMLInputElement>("#settings-ai-api-key")!;
    await changeInput(apiKey, secret);
    await chooseAIMode("AI is off");
    const save = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Save AI settings")!;
    await act(async () => save.click());
    await flushEffects();

    expect(mocks.saveAISettings).toHaveBeenCalledTimes(1);
    expect(mocks.publishAIProcessingMode).not.toHaveBeenCalled();
    const alerts = [...container.querySelectorAll<HTMLElement>('[role="alert"]')];
    expect(alerts).toHaveLength(1);
    expect(alerts[0].textContent).toContain("Failed to save AI settings");
    expect(alerts[0].textContent).toContain("[redacted]");
    expect(container.textContent).not.toContain(secret);
    expect(aiModeValue()).toBe("AI is off");
    expect(container.querySelector("[data-ai-save-bar]")?.textContent).toContain("Current active AI mode: Using cloud AI");
    expect(container.querySelector("[data-ai-save-bar]")?.textContent).toContain("Unsaved draft mode: AI is off");
    expect(container.querySelector('[data-ai-settings-state="error"]')?.textContent).toBe("The last successfully saved AI settings remain active.");
    expect(save.disabled).toBe(false);

    mocks.saveAISettings.mockResolvedValue({ ...initialAISettings(), enabled: false });
    mocks.getAISettings.mockResolvedValue({ ...initialAISettings(), enabled: false });
    await act(async () => save.click());
    await flushEffects();
    expect(mocks.publishAIProcessingMode).toHaveBeenCalledWith({ enabled: false, provider: "openai_compatible" });
    expect(container.querySelectorAll('[role="alert"]')).toHaveLength(0);
    expect(container.querySelector("fieldset[data-ai-dirty]")?.getAttribute("data-ai-dirty")).toBe("false");
  });

  it("publishes runtime only after save success and clears the dirty draft", async () => {
    await act(async () => requestSettingsSection("settings-ai"));
    const saved = { ...initialAISettings(), enabled: false };
    mocks.saveAISettings.mockResolvedValue(saved);
    mocks.getAISettings.mockResolvedValue(saved);
    await chooseAIMode("AI is off");
    const save = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Save AI settings")!;
    await act(async () => save.click());
    await flushEffects();

    expect(mocks.publishAIProcessingMode).toHaveBeenCalledWith({ enabled: false, provider: "openai_compatible" });
    expect(container.querySelector("fieldset[data-ai-dirty]")?.getAttribute("data-ai-dirty")).toBe("false");
    expect(container.querySelector("[data-ai-unsaved-draft]")).toBeNull();
    expect(save.disabled).toBe(true);
    expect(container.querySelectorAll('[role="alert"]')).toHaveLength(0);
    expect(container.querySelector('[data-ai-status-region] [role="status"]')?.textContent).toContain("AI settings saved");
    expect(container.querySelector("[data-ai-status-region]")?.querySelectorAll('[role="status"]')).toHaveLength(1);
  });

  it("finds the API key without opening advanced settings and keeps actions outside the scroll area", async () => {
    const search = container.querySelector<HTMLInputElement>("[data-settings-search-input]")!;
    expect(container.querySelector("[data-ai-save-bar]")).toBeNull();
    await changeInput(search, "apikey");
    const result = container.querySelector<HTMLButtonElement>('[data-settings-search-target="settings-ai-api-key"]')!;
    expect(result.textContent).toContain("API key");
    await act(async () => result.click());
    await flushEffects();
    const field = container.querySelector<HTMLInputElement>("#settings-ai-api-key")!;
    expect(field.closest("details")).toBeNull();
    expect(field.closest("[hidden]")).toBeNull();
    expect(container.querySelector("#settings-ai details[open]")).toBeNull();
    expect(field.type).toBe("password");
    const toggle = container.querySelector<HTMLButtonElement>("[data-settings-secret-toggle]")!;
    await act(async () => { toggle.focus(); toggle.click(); });
    expect(field.type).toBe("text");
    await act(async () => field.focus());
    expect(field.type).toBe("text");
    await act(async () => search.focus());
    expect(field.type).toBe("password");
    expect(container.querySelector("#settings-ai-model")?.closest("details")).toBeNull();
    const bar = container.querySelector("[data-ai-save-bar]")!;
    expect(bar.closest("[data-settings-scroll-container]")).toBeNull();
    expect(bar.querySelector("button")?.disabled).toBe(true);
  });

  it("routes API key searches to the mode selector when using Ollama", async () => {
    await act(async () => requestSettingsSection("settings-ai"));
    await chooseAIMode("Using a local model");
    expect(container.querySelector("#settings-ai-api-key")).toBeNull();
    await changeInput(container.querySelector<HTMLInputElement>("[data-settings-search-input]")!, "apikey");
    const result = container.querySelector<HTMLButtonElement>('[data-settings-search-target="settings-ai-mode"]')!;
    await act(async () => result.click());
    await flushEffects();
    expect(document.activeElement).toBe(container.querySelector('#settings-ai-mode [aria-checked="true"]'));
    expect(container.querySelector("#settings-ai-api-key")).toBeNull();
    expect(mocks.saveAISettings).not.toHaveBeenCalled();
  });

  it("has one editable provider and hides a revealed API key on provider, section, mode, advanced, and save transitions", async () => {
    expect(container.querySelectorAll("select[id*='provider']")).toHaveLength(1);
    const details = container.querySelector<HTMLDetailsElement>("#settings-ai details")!;
    await act(async () => details.querySelector("summary")?.click());
    const reveal = () => container.querySelector<HTMLButtonElement>("[data-settings-secret-toggle]")?.click();
    const keyType = () => container.querySelector<HTMLInputElement>("#settings-ai-api-key")?.type;

    await act(async () => reveal());
    expect(keyType()).toBe("text");
    const provider = container.querySelector<HTMLSelectElement>("#settings-ai-provider")!;
    provider.value = "custom";
    await act(async () => provider.dispatchEvent(new Event("change", { bubbles: true })));
    expect(keyType()).toBe("password");

    await act(async () => reveal());
    await act(async () => container.querySelector<HTMLButtonElement>('[data-settings-section="settings-advanced"]')?.click());
    expect(keyType()).toBe("password");
    await act(async () => container.querySelector<HTMLButtonElement>('[data-settings-section="settings-ai"]')?.click());

    await act(async () => reveal());
    await act(async () => container.querySelector<HTMLButtonElement>('[data-settings-section="settings-advanced"]')?.click());
    expect(keyType()).toBe("password");
    await act(async () => container.querySelector<HTMLButtonElement>('[data-settings-section="settings-ai"]')?.click());

    await act(async () => reveal());
    await chooseAIMode("AI is off");
    expect(keyType()).toBe("password");

    await chooseAIMode("Using cloud AI");
    await act(async () => reveal());
    await act(async () => details.querySelector("summary")?.click());
    expect(keyType()).toBe("password");

    await act(async () => details.querySelector("summary")?.click());
    await act(async () => reveal());
    const model = container.querySelector<HTMLInputElement>("#settings-ai-model")!;
    model.value = "saved-model";
    await act(async () => model.dispatchEvent(new Event("input", { bubbles: true })));
    mocks.saveAISettings.mockImplementation(async (next: AISettings) => next);
    mocks.getAISettings.mockResolvedValue({ ...initialAISettings(), model: "saved-model" });
    const save = [...container.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Save AI settings")!;
    await act(async () => save.click());
    await flushEffects();
    expect(keyType()).toBe("password");

    await act(async () => reveal());
    await chooseSettingSelect("settings-ai-classification-preset", "Fast");
    expect(keyType()).toBe("text");
    mocks.saveAISettings.mockRejectedValueOnce(new Error("expected test failure"));
    await act(async () => save.click());
    await flushEffects();
    expect(keyType()).toBe("password");

    await act(async () => requestSettingsSection("settings-about"));
    const developerSwitch = container.querySelector<HTMLInputElement>("#settings-developer-mode")!;
    await act(async () => developerSwitch.click());
    expect(container.querySelector<HTMLInputElement>("#settings-ai-api-key")?.type).toBe("password");
    expect(container.querySelector("#settings-ai-batch-size")).toBeNull();

    await act(async () => root.render(null));
    window.localStorage.setItem("zc-developer-mode", "true");
    await act(async () => root.render(<SettingsView />));
    await flushEffects();
    expect(container.querySelector<HTMLInputElement>("#settings-ai-api-key")?.type).toBe("password");
  });
});


function globalSearchProps(noop: () => void): GlobalSearchSettingsSectionProps {
  const t = makeTranslator("en");
  return {
    t, platform: "win32", searchHotkey: "CmdOrCtrl+K", hotkey: "Ctrl K", isRecordingHotkey: false,
    recordingHotkeyPreview: "", hotkeyCaptureRef: { current: null }, globalHotkeyError: "", globalHotkeyStatus: null,
    searchScopeMode: "custom_roots", customSearchRoots: [{ id: "unindexed-f", path: "F:/owned-fixture", label: "F fixture", enabled: true, createdAt: "2026-10-24" }],
    pendingBackgroundRoots: [], currentBackgroundRoot: null, isBackgroundIndexing: false, completedBackgroundRoots: ["F:/owned-fixture"], failedBackgroundRoots: [],
    onStartRecording: noop, onUpdateHotkey: noop, onSearchScopeMode: noop, onAddSearchRoot: noop, onSetSearchRootEnabled: noop,
    onIndexSearchRootNow: noop, onRequestDelete: noop, backgroundRootState: () => "completed"
  };
}

it("reports only confirmed global shortcuts, including a restored previous binding", () => {
  const props = globalSearchProps(vi.fn());
  const { t } = props;
  const render = (globalHotkeyStatus: GlobalSearchSettingsSectionProps["globalHotkeyStatus"]) =>
    renderToStaticMarkup(<GlobalSearchSettingsSection {...props} globalHotkeyStatus={globalHotkeyStatus} />);
  expect(render(null)).toContain(t("hotkeyUnconfirmed"));
  const failure = { requestedAccelerator: "CmdOrCtrl+K", effectiveAccelerator: null,
    registered: false, error: "unavailable", revision: 2 };
  const unavailable = render(failure);
  expect(unavailable).toContain(t("hotkeyNotRegistered"));
  expect(unavailable).not.toContain(t("hotkeyActiveHint"));
  const restored = render({ ...failure, registered: true, effectiveAccelerator: "Alt+Space" });
  expect(restored).toContain(t("hotkeyConflictHint"));
  expect(restored).toContain(t("hotkeyEffective") + " <kbd>Alt Space</kbd>");
});

it("does not offer Windows folder-index controls as Global Search coverage", () => {
  const noop = vi.fn();
  const props = globalSearchProps(noop);
  const { t } = props;
  const markup = renderToStaticMarkup(<GlobalSearchSettingsSection {...props} />);
  expect(markup).toContain(t("globalSearchWindowsScopeDesc"));
  expect(markup).toContain(t("globalSearchManage"));
  expect(markup).not.toContain(t("indexNow"));
  expect(markup).not.toContain(t("searchScopeCustomRoots"));
  expect(noop).not.toHaveBeenCalled();
});
