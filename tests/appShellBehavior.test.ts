import { describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { makeTranslator } from "../src/i18n";
import { AIProcessingModeStatus, openAIProcessingModeSettings, ShellViewHeading } from "../src/components/AppShell";
import { filesForCurrentQuery } from "../src/components/CommandModal";
import { organizationPlanPendingReview } from "../src/store/useOrganizationPlanStore";
import type { AISettings, FileRecord, GlobalSearchResult, OperationLog } from "../src/types/domain";

const t = makeTranslator("zh");

async function commandModule() {
  return import("../src/components/spotlight/commandRegistry").catch(() => ({} as any));
}

async function modelModule() {
  return import("../src/components/spotlight/spotlightModel").catch(() => ({} as any));
}

async function aiModule() {
  return import("../src/store/useAIProcessingModeStore").catch(() => ({} as any));
}

async function focusModule() {
  return import("../src/components/spotlight/focusTrap").catch(() => ({} as any));
}

function aiSettings(enabled: boolean, provider: AISettings["provider"]): AISettings {
  return { enabled, provider } as AISettings;
}

function file(id: string, name: string, fileType: string, modifiedAt: string, lastOpenedAt?: string): FileRecord {
  return {
    id,
    name,
    file_type: fileType,
    modified_at: modifiedAt,
    last_opened_at: lastOpenedAt
  } as FileRecord;
}

function operation(id: string, createdAt: string): OperationLog {
  return {
    id,
    created_at: createdAt,
    operation_type: "move",
    old_name: `old-${id}`,
    new_name: `new-${id}`,
    status: "success"
  } as OperationLog;
}

describe("App Shell v4.1 behavior", () => {
  it("models AI processing mode as loading, disabled, local, cloud, failed, and immediate updates", async () => {
    const module = await aiModule();
    expect(module.createAIProcessingModeController).toBeTypeOf("function");

    const controller = module.createAIProcessingModeController();
    expect(controller.getState().status).toBe("loading");

    await controller.load(async () => aiSettings(false, "openai_compatible"));
    expect(module.resolveAIProcessingMode(controller.getState())).toBe("disabled");

    await controller.load(async () => aiSettings(true, "ollama"));
    expect(module.resolveAIProcessingMode(controller.getState())).toBe("local");

    controller.publish(aiSettings(true, "openai_compatible"));
    expect(module.resolveAIProcessingMode(controller.getState())).toBe("cloud");

    await controller.load(async () => Promise.reject(new Error("offline")));
    expect(module.resolveAIProcessingMode(controller.getState())).toBe("failed");
    expect(controller.getState().error).toBe("offline");
  });

  it("keeps healthy loading/disabled AI out of persistent chrome while visible modes keep semantic icons and failed recovery", () => {
    const hiddenStates = [
      { status: "loading", settings: null, error: "" },
      { status: "ready", settings: aiSettings(false, "openai_compatible"), error: "" }
    ] as const;

    for (const state of hiddenStates) {
      const html = renderToStaticMarkup(createElement(AIProcessingModeStatus, { state, t, onCheckSettings: vi.fn() }));
      expect(html).toBe("");
    }

    const visibleStates = [
      { status: "failed", settings: null, error: "offline", icon: "warning", tone: "--zc-warning-text" },
      { status: "ready", settings: aiSettings(true, "ollama"), error: "", icon: "local", tone: "--zc-success-text" },
      { status: "ready", settings: aiSettings(true, "openai_compatible"), error: "", icon: "cloud", tone: "--zc-info-text" }
    ] as const;

    for (const item of visibleStates) {
      const html = renderToStaticMarkup(createElement(AIProcessingModeStatus, { state: item, t, onCheckSettings: vi.fn() }));
      expect(html).toContain(`data-ai-mode-icon="${item.icon}"`);
      expect(html).toContain(item.tone);
    }

    const failedHtml = renderToStaticMarkup(createElement(AIProcessingModeStatus, { state: visibleStates[0], t, onCheckSettings: vi.fn() }));
    expect(failedHtml).toContain("检查设置");

    const setView = vi.fn();
    const openSection = vi.fn();
    openAIProcessingModeSettings(setView, openSection);
    expect(setView).toHaveBeenCalledWith("settings");
    expect(openSection).toHaveBeenCalledWith("settings-ai");
  });

  it("never mixes file results from the previous query into a new query", () => {
    const previousFiles = [file("old", "旧结果.txt", "document", "2026-07-10T10:00:00Z")];
    expect(filesForCurrentQuery("新查询", "旧查询", previousFiles)).toEqual([]);
    expect(filesForCurrentQuery("新查询", "新查询", previousFiles)).toBe(previousFiles);
  });

  it("queries the complete client command registry", async () => {
    const module = await commandModule();
    expect(module.createCommandRegistry).toBeTypeOf("function");

    const registry = module.createCommandRegistry(t);
    expect(registry.map((command: any) => command.id)).toEqual(expect.arrayContaining([
      "overview",
      "library",
      "suggestions",
      "cleanup",
      "history",
      "automation",
      "settings",
      "search-scope-settings",
      "theme-settings",
      "ai-settings"
    ]));
    expect(registry.find((command: any) => command.id === "suggestions")?.label).toBe("整理文件");
    expect(module.queryCommandRegistry("AI", registry).map((command: any) => command.id)).toContain("ai-settings");
    expect(module.queryCommandRegistry("搜索范围", registry).map((command: any) => command.id)).toContain("search-scope-settings");
  });

  it("merges file and command results and groups folders separately from commands", async () => {
    const commands = await commandModule();
    const model = await modelModule();
    const registry = commands.createCommandRegistry(t);
    const commandResults = commands.queryCommandRegistry("设置", registry);
    const entries: GlobalSearchResult[] = [
      { id: "file-1", name: "设置说明.md", path: "C:/设置说明.md", extension: "md", isDirectory: false, volumeId: "v", platformFileId: "p1", size: 1, createdAtFs: null, modifiedAtFs: null, fileAttributes: 0, isHidden: false, isSystem: false, sourceProvider: "test", managed: false, rank: -1 },
      { id: "folder-1", name: "设置备份", path: "C:/设置备份", extension: "", isDirectory: true, volumeId: "v", platformFileId: "p2", size: 0, createdAtFs: null, modifiedAtFs: null, fileAttributes: 0, isHidden: false, isSystem: false, sourceProvider: "test", managed: false, rank: -1 }
    ];

    const merged = model.mergeSpotlightResults(entries, commandResults);
    expect(merged.some((item: any) => item.kind === "global")).toBe(true);
    expect(merged.some((item: any) => item.kind === "command")).toBe(true);
    const groups = model.groupSpotlightResults(merged);
    expect(groups.map((group: any) => group.type)).toEqual(["files", "settings"]);
    expect(groups.find((group: any) => group.type === "files")?.items.map((item: any) => item.entry.id)).toEqual(["file-1", "folder-1"]);
  });

  it("derives the Organize badge from a reviewable durable plan, not a historical active plan", () => {
    const historicalPlan = { id: "completed", status: "completed", effectiveSummary: { pendingReview: 0 } } as any;
    const reviewablePlan = { id: "ready", status: "ready", effectiveSummary: { pendingReview: 7 } } as any;

    expect(organizationPlanPendingReview([historicalPlan, reviewablePlan], historicalPlan)).toBe(7);
  });

  it("keeps backend Global Search order when files and folders share one display group", async () => {
    const model = await modelModule();
    const entries: GlobalSearchResult[] = [
      { id: "folder-first", name: "A", path: "C:/A", extension: "", isDirectory: true, volumeId: "v", platformFileId: "p1", size: 0, createdAtFs: null, modifiedAtFs: null, fileAttributes: 0, isHidden: false, isSystem: false, sourceProvider: "test", managed: false, rank: 1 },
      { id: "file-second", name: "B", path: "C:/B", extension: "txt", isDirectory: false, volumeId: "v", platformFileId: "p2", size: 2, createdAtFs: null, modifiedAtFs: null, fileAttributes: 0, isHidden: false, isSystem: false, sourceProvider: "test", managed: false, rank: 2 },
      { id: "folder-third", name: "C", path: "C:/C", extension: "", isDirectory: true, volumeId: "v", platformFileId: "p3", size: 0, createdAtFs: null, modifiedAtFs: null, fileAttributes: 0, isHidden: false, isSystem: false, sourceProvider: "test", managed: false, rank: 3 }
    ];

    const groups = model.groupSpotlightResults(model.mergeSpotlightResults(entries, []));
    expect(groups).toHaveLength(1);
    expect(groups[0].type).toBe("files");
    expect(groups[0].items.map((item: any) => item.entry.id)).toEqual(["folder-first", "file-second", "folder-third"]);
  });

  it("does not synthesize recent activity from the current File Library page", async () => {
    const model = await modelModule();
    const commands = await commandModule();

    expect(model.selectRecentFiles).toBeUndefined();
    expect(model.selectRecentOperations).toBeUndefined();
    expect(model.buildRecentGroups).toBeUndefined();
    expect(commands.SPOTLIGHT_COMMAND_CATALOG.map((item: any) => item.id))
      .toEqual(commands.createCommandRegistry(t).map((item: any) => item.id));
    const mainOnly = {
      ...commands.SPOTLIGHT_COMMAND_CATALOG[0],
      availability: ["main"]
    };
    expect(commands.resolveSpotlightCommandAvailability(mainOnly, "standalone")).toEqual({
      enabled: false,
      disabledReason: "command_surface_unavailable"
    });
  });

  it("executes the search range command as a real settings-section action", async () => {
    const module = await commandModule();
    const command = module.createCommandRegistry(t).find((item: any) => item.id === "search-scope-settings");
    const setView = vi.fn();
    const requestSettingsSection = vi.fn();
    const onClose = vi.fn();

    module.executeSpotlightCommand(command, { setView, requestSettingsSection, onClose });

    expect(setView).toHaveBeenCalledWith("settings");
    expect(requestSettingsSection).toHaveBeenCalledWith("settings-search-scope");
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("cycles Tab and Shift+Tab within a dialog and restores the trigger", async () => {
    const module = await focusModule();
    expect(module.cycleDialogFocus).toBeTypeOf("function");
    const first = { focus: vi.fn() };
    const last = { focus: vi.fn() };
    const preventDefault = vi.fn();

    module.cycleDialogFocus({ key: "Tab", shiftKey: false, preventDefault }, [first, last], last);
    expect(preventDefault).toHaveBeenCalledOnce();
    expect(first.focus).toHaveBeenCalledOnce();

    module.cycleDialogFocus({ key: "Tab", shiftKey: true, preventDefault }, [first, last], first);
    expect(last.focus).toHaveBeenCalledOnce();

    module.restoreDialogFocus(last);
    expect(last.focus).toHaveBeenCalledTimes(2);
  });

  it("localizes Spotlight keyboard hints in Chinese", () => {
    expect(t("commandNavigateHint")).toBe("移动选择");
    expect(t("commandCloseHint")).toBe("关闭");
  });

  it("keeps the workspace heading in the shell without injecting scanner actions", () => {
    const html = renderToStaticMarkup(createElement(ShellViewHeading, {
      view: "settings",
      activeLabel: "偏好设置",
      headingDescription: "设置说明"
    }));

    expect(html).toContain("偏好设置");
    expect(html).not.toContain("选择文件夹");
    expect(html).not.toContain("扫描用户空间");
    const overviewHeading = renderToStaticMarkup(createElement(ShellViewHeading, {
      view: "scanner",
      activeLabel: "概览",
      headingDescription: ""
    }));
    expect(overviewHeading).toContain("概览");
    expect(overviewHeading).not.toContain("选择文件夹");
    expect(overviewHeading).not.toContain("扫描用户空间");
  });
});
