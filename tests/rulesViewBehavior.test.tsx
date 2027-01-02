// @vitest-environment happy-dom

import { act, createElement, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { tauriApi } from "../src/api/tauriApi";
import { ChromeProvider, RulesProvider, type ChromeContextValue, type RulesContextValue } from "../src/contexts/AppContexts";
import { makeTranslator } from "../src/i18n";
import { resetModalInfrastructureForTests } from "../src/components/modal/ModalPortal";
import { useManagedScope } from "../src/store/managedScope";
import { useRuleProposalStore } from "../src/store/useRuleProposalStore";
import { useRulesStore } from "../src/store/useRulesStore";
import type { AISettings, Rule, RuleProposal } from "../src/types/domain";
import { RulesView } from "../src/views/rules/RulesView";

const t = makeTranslator("en");
const chrome = { t, setView: vi.fn() } as unknown as ChromeContextValue;
const initialRules: Rule[] = [rule("rule-a", "First rule", true), rule("rule-b", "Second rule", true), rule("rule-c", "Third rule", false)];

type HarnessProps = {
  initialRules?: Rule[];
  saveMode?: "success" | "throw";
  deleteMode?: "success" | "false" | "throw";
  toggleGate?: Promise<void>;
  toggleGateByRule?: Partial<Record<string, Promise<void>>>;
  toggleFailureIds?: string[];
  onToggle?: (id: string) => void;
};

function RulesHarness({ initialRules: configuredRules, saveMode = "success", deleteMode = "success", toggleGate, toggleGateByRule, toggleFailureIds = [], onToggle }: HarnessProps) {
  const [rules, setRules] = useState(() => configuredRules ?? initialRules);
  const value: RulesContextValue = {
    rules,
    saveRule: async (next) => {
      if (saveMode === "throw") throw new Error("sqlite offline");
      setRules((current) => current.map((rule) => rule.id === next.id ? next : rule));
    },
    toggleRuleEnabled: async (rule, enabled) => {
      onToggle?.(rule.id);
      if (toggleGateByRule?.[rule.id]) await toggleGateByRule[rule.id];
      if (toggleGate) await toggleGate;
      if (toggleFailureIds.includes(rule.id)) throw new Error("sqlite offline");
      setRules((current) => current.map((item) => item.id === rule.id ? { ...item, enabled } : item));
    },
    deleteRule: async (rule) => {
      if (deleteMode === "throw") throw new Error("sqlite offline");
      if (deleteMode === "false") return false;
      setRules((current) => current.filter((item) => item.id !== rule.id));
      return true;
    }
  };
  return createElement(ChromeProvider, { value: chrome, children: createElement(RulesProvider, { value, children: createElement(RulesView) }) });
}

function rule(id: string, name: string, enabled: boolean): Rule {
  return {
    id,
    name,
    source: "user",
    enabled,
    priority: 75,
    weight: 75,
    root_operator: "AND",
    groups: [{ id: `${id}-group`, operator: "AND", conditions: [{ id: `${id}-condition`, field: "name", operator: "contains", value: id }] }],
    action: { purpose: "Project", lifecycle: "Inbox" },
    created_at: "2026-07-14T00:00:00Z",
    updated_at: "2026-07-14T00:00:00Z"
  };
}

function proposal(name = "Candidate rule"): RuleProposal {
  return {
    id: "proposal-1",
    status: "ready",
    intentKind: "create",
    targetRuleId: null,
    baseRuleRevision: null,
    prompt: "Group reports",
    promptFingerprint: "prompt-fingerprint",
    providerKind: null,
    providerPreset: null,
    model: null,
    candidateOrigin: "provider",
    astVersion: 1,
    candidate: {
      astVersion: 1,
      name,
      priority: 75,
      weight: 75,
      rootOperator: "AND",
      groups: [{ id: "proposal-group", operator: "AND", conditions: [{ id: "proposal-condition", field: "name", operator: "contains", value: "report" }] }],
      action: { purpose: "Project", lifecycle: "Inbox" }
    },
    candidateFingerprint: "candidate-fingerprint",
    summary: "A candidate rule",
    clarifications: [],
    validation: { valid: true, permissionClass: "allow", requiresConfirmation: false, broadMatch: false, codes: [], warnings: [] },
    appliedRuleId: null,
    revision: 1,
    lastErrorCode: null,
    lastErrorDetail: null,
    createdAt: 1,
    updatedAt: 1,
    generatedAt: 1,
    appliedAt: null
  };
}

function setInputValue(input: HTMLInputElement, value: string) {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, value);
  input.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: value }));
}

function makeFocusable(element: HTMLElement) {
  Object.defineProperty(element, "getClientRects", {
    configurable: true,
    value: () => [{ width: 120, height: 40, top: 0, left: 0, right: 120, bottom: 40 }]
  });
}

describe("automation rule workspace behavior", () => {
  let root: Root;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    document.body.innerHTML = '<div id="app-shell-content"></div><div id="test-root"></div>';
    useManagedScope.setState({ scope: { kind: "all" } });
    useRulesStore.setState({ catalogRevision: 1 });
    useRuleProposalStore.setState({
      proposals: [],
      activeId: "",
      impact: null,
      generationOwner: null,
      busy: false,
      error: ""
    });
    vi.spyOn(tauriApi, "listRuleProposals").mockResolvedValue({ proposals: [], nextCursor: null, hasMore: false });
    vi.spyOn(tauriApi, "getAISettings").mockResolvedValue({
      enabled: false,
      provider: "openai_compatible",
      preset: "deepseek",
      model: ""
    } as AISettings);
    vi.spyOn(tauriApi, "listScanRoots").mockResolvedValue([]);
    Object.defineProperty(window, "innerWidth", { value: 1440, writable: true, configurable: true });
    Object.defineProperty(window, "matchMedia", { configurable: true, value: (query: string) => ({
      matches: query.includes("max-width") ? window.innerWidth <= Number(query.match(/(\d+)px/)?.[1] ?? 0) : true,
      media: query,
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn()
    }) as unknown as MediaQueryList });
    root = createRoot(document.getElementById("test-root")!);
  });

  afterEach(() => {
    act(() => root.unmount());
    vi.restoreAllMocks();
    resetModalInfrastructureForTests();
    document.body.innerHTML = "";
  });

  async function renderRules(props: HarnessProps = {}) {
    await act(async () => root.render(createElement(RulesHarness, props)));
  }

  async function openManualBuilder(trigger: HTMLButtonElement) {
    await act(async () => trigger.click());
    const manual = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Build manually"))!;
    await act(async () => manual.click());
  }

  async function completeRun(props: HarnessProps = {}) {
    vi.spyOn(tauriApi, "executeRulesForScopeV2").mockResolvedValue(executionResult({ scanned: 1, updated: 1, skipped: 0, needsConfirmation: 0 }));
    await renderRules(props);
    const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => run.click());
    const confirm = Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => confirm.click());
    await act(async () => Promise.resolve());
  }

  function rowButtons() {
    return Array.from(document.querySelectorAll<HTMLButtonElement>("[data-rule-row-content]"));
  }

  function detailsAreVisible() {
    let current = document.querySelector<HTMLElement>("#automation-inspector-title");
    while (current) {
      if (current.className.includes("hidden")) return false;
      current = current.parentElement;
    }
    return Boolean(document.querySelector("#automation-inspector-title"));
  }

  it("keeps row keyboard focus separate from detail activation and gives the switch its own action", async () => {
    Object.defineProperty(window, "innerWidth", { value: 900, writable: true, configurable: true });
    const onToggle = vi.fn();
    let resolveToggle!: () => void;
    const toggleGate = new Promise<void>((resolve) => { resolveToggle = resolve; });
    await renderRules({ onToggle, toggleGate });
    const [first, second] = rowButtons();

    first.focus();
    await act(async () => first.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })));
    expect(document.activeElement).toBe(second);
    expect(detailsAreVisible()).toBe(false);

    await act(async () => second.click());
    expect(document.querySelector("#automation-inspector-title")?.textContent).toContain("Second rule");
    await act(async () => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    expect(detailsAreVisible()).toBe(false);
    expect(document.activeElement).toBe(second);

    const switchButton = document.querySelectorAll<HTMLButtonElement>('[role="switch"]')[1];
    await act(async () => switchButton.click());
    expect(onToggle).toHaveBeenCalledOnce();
    expect(detailsAreVisible()).toBe(false);
    expect(switchButton.getAttribute("aria-checked")).toBe("true");
    expect(document.querySelectorAll<HTMLButtonElement>('[role="switch"]')[1].disabled).toBe(true);
    await act(async () => { resolveToggle(); await toggleGate; });
    expect(document.querySelectorAll<HTMLButtonElement>('[role="switch"]')[1].getAttribute("aria-checked")).toBe("false");
  });

  it("deletes successfully and focuses the next row, while a false result keeps confirmation open", async () => {
    await renderRules();
    await act(async () => document.querySelector<HTMLButtonElement>('button[aria-label="Delete rule"]')!.click());
    const confirm = () => Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent === "Delete rule")!;
    await act(async () => confirm().click());
    expect(document.querySelectorAll("[data-rule-row-content]")).toHaveLength(2);
    expect(document.querySelector("#automation-inspector-title")?.textContent).toContain("Second rule");

    await act(async () => root.render(createElement(RulesHarness, { key: "failure", deleteMode: "false" })));
    await act(async () => document.querySelector<HTMLButtonElement>('button[aria-label="Delete rule"]')!.click());
    await act(async () => confirm().click());
    expect(document.querySelector("[role=alertdialog]")).toBeTruthy();
    expect(document.querySelector("[role=alert]")?.textContent).toContain("Rule delete failed");
    expect(document.querySelectorAll("[data-rule-row-content]")).toHaveLength(3);
  });

  it("returns to the empty state and restores focus after deleting the last rule", async () => {
    await renderRules({ initialRules: [rule("only-rule", "Only rule", true)] });
    await act(async () => document.querySelector<HTMLButtonElement>('button[aria-label="Delete rule"]')!.click());
    const confirm = () => Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent === "Delete rule")!;
    await act(async () => confirm().click());
    const createFirst = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create first rule") ?? null;
    expect(createFirst).toBeTruthy();
    expect(document.activeElement).toBe(createFirst);
  });

  it("rejects a stale scope result and does not let it overwrite a newer run", async () => {
    const firstRun = deferred(executionResult({ scanned: 1, updated: 1, skipped: 0, needsConfirmation: 0 }));
    const secondRun = deferred(executionResult({ scanned: 2, updated: 2, skipped: 0, needsConfirmation: 0 }));
    vi.spyOn(tauriApi, "executeRulesForScopeV2")
      .mockReturnValueOnce(firstRun.promise)
      .mockReturnValueOnce(secondRun.promise);
    await renderRules();

    const openRunConfirmation = async () => {
      const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
      await act(async () => run.click());
      const confirm = Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
      await act(async () => confirm.click());
    };

    await openRunConfirmation();
    useManagedScope.getState().setScope({ kind: "roots", roots: ["C:/new-scope"] });
    await act(async () => Promise.resolve());
    await openRunConfirmation();
    expect(document.querySelector('[role="status"]')?.textContent).toContain("Recalculating compatibility classification fields");

    await act(async () => { firstRun.resolve(); await firstRun.promise; });
    expect(document.querySelector('[role="status"]')?.textContent).toContain("Recalculating compatibility classification fields");
    await act(async () => { secondRun.resolve(); await secondRun.promise; await Promise.resolve(); await new Promise<void>((resolve) => setTimeout(resolve, 0)); });
    expect(document.querySelector('[role="status"]')?.textContent).toContain("Recalculated 2");
  });

  it("invalidates a pending run when a rule is toggled", async () => {
    const pendingRun = deferred(executionResult({ scanned: 1, updated: 1, skipped: 0, needsConfirmation: 0 }));
    vi.spyOn(tauriApi, "executeRulesForScopeV2").mockReturnValue(pendingRun.promise);
    let resolveToggle!: () => void;
    const toggleGate = new Promise<void>((resolve) => { resolveToggle = resolve; });
    await renderRules({ toggleGate });
    const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => run.click());
    const confirm = Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => confirm.click());

    const firstSwitch = document.querySelector<HTMLButtonElement>('[role="switch"]')!;
    await act(async () => firstSwitch.click());
    resolveToggle();
    await act(async () => { await toggleGate; await Promise.resolve(); });
    await act(async () => { pendingRun.resolve(); await pendingRun.promise; });
    expect(document.querySelector('[role="status"]')?.textContent).toContain("previous compatibility-field result has expired");
    expect(document.querySelector('[role="status"]')?.textContent).not.toContain("Updated 1");
  });

  it("marks a completed result stale after a rule edit", async () => {
    await completeRun();
    const edit = document.querySelector<HTMLButtonElement>('button[aria-label="Edit rule"]')!;
    edit.focus();
    await act(async () => edit.click());
    const name = document.querySelector<HTMLInputElement>('input[value="First rule"]')!;
    await act(async () => setInputValue(name, "Edited rule"));
    const save = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Save rule")!;
    await act(async () => save.click());
    expect(document.querySelector('[role="status"]')?.textContent).toContain("previous compatibility-field result has expired");
  });

  it("reports a durable rule save with rule-specific feedback", async () => {
    await renderRules();
    const topCreate = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create rule")!;
    await openManualBuilder(topCreate);
    const [name, value] = Array.from(document.querySelectorAll<HTMLInputElement>('input:not([type="number"])'));
    await act(async () => {
      setInputValue(name, "Saved rule");
      setInputValue(value, "report");
    });
    const save = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Save rule")!;
    await act(async () => save.click());

    expect(document.querySelector('[role="status"]')?.textContent).toContain("Rule saved");
    expect(document.body.textContent).not.toContain("Proposal candidate updated");
  });

  it("reports a durable rule save failure without claiming success", async () => {
    await renderRules({ saveMode: "throw" });
    const topCreate = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create rule")!;
    await openManualBuilder(topCreate);
    const [name, value] = Array.from(document.querySelectorAll<HTMLInputElement>('input:not([type="number"])'));
    await act(async () => {
      setInputValue(name, "Failed rule");
      setInputValue(value, "report");
    });
    const save = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Save rule")!;
    await act(async () => save.click());

    expect(Array.from(document.querySelectorAll('[role="alert"]')).some((node) => node.textContent?.includes("Rule save failed"))).toBe(true);
    expect(document.body.textContent).not.toContain("Rule saved; new rules remain paused.");
  });

  it("reports a proposal candidate save with proposal-specific feedback", async () => {
    const current = proposal();
    const replaced = proposal("Edited candidate");
    replaced.revision = 2;
    vi.spyOn(tauriApi, "listRuleProposals").mockResolvedValue({ proposals: [current], nextCursor: null, hasMore: false });
    vi.spyOn(tauriApi, "replaceRuleProposalCandidate").mockResolvedValue(replaced);
    await renderRules();
    const topCreate = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create rule")!;
    await act(async () => topCreate.click());
    const describe = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Describe with natural language"))!;
    await act(async () => describe.click());
    const edit = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Edit candidate")!;
    await act(async () => edit.click());
    const save = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Save rule")!;
    await act(async () => save.click());

    expect(document.querySelector('[role="status"]')?.textContent).toContain("Proposal candidate updated");
    expect(document.body.textContent).not.toContain("Rule saved; new rules remain paused.");
  });

  it("reports a proposal candidate save failure without claiming a rule was saved", async () => {
    const current = proposal();
    vi.spyOn(tauriApi, "listRuleProposals").mockResolvedValue({ proposals: [current], nextCursor: null, hasMore: false });
    vi.spyOn(tauriApi, "replaceRuleProposalCandidate").mockRejectedValue(new Error("proposal offline"));
    await renderRules();
    const topCreate = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create rule")!;
    await act(async () => topCreate.click());
    const describe = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Describe with natural language"))!;
    await act(async () => describe.click());
    const edit = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Edit candidate")!;
    await act(async () => edit.click());
    const save = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Save rule")!;
    await act(async () => save.click());

    expect(Array.from(document.querySelectorAll('[role="alert"]')).some((node) => node.textContent?.includes("Proposal candidate save failed"))).toBe(true);
    expect(document.body.textContent).not.toContain("Rule saved; new rules remain paused.");
  });

  it("marks a completed result stale after a rule toggle", async () => {
    await completeRun();
    await act(async () => document.querySelector<HTMLButtonElement>('[role="switch"]')!.click());
    expect(document.querySelector('[role="status"]')?.textContent).toContain("previous compatibility-field result has expired");
  });

  it("marks a completed result stale after a rule delete", async () => {
    await completeRun({ initialRules: [rule("only-rule", "Only rule", true)] });
    await act(async () => document.querySelector<HTMLButtonElement>('button[aria-label="Delete rule"]')!.click());
    const confirm = Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent === "Delete rule")!;
    await act(async () => confirm.click());
    expect(document.querySelector('[role="status"]')?.textContent).toContain("previous compatibility-field result has expired");
  });

  it("marks a completed result stale after a scope change", async () => {
    await completeRun();
    act(() => useManagedScope.getState().setScope({ kind: "roots", roots: ["C:/changed-scope"] }));
    await act(async () => Promise.resolve());
    expect(document.querySelector('[role="status"]')?.textContent).toContain("previous compatibility-field result has expired");
  });

  it("keeps a stale state after the old response resolves", async () => {
    const pending = deferred(executionResult({ scanned: 1, updated: 1, skipped: 0, needsConfirmation: 0 }));
    vi.spyOn(tauriApi, "executeRulesForScopeV2").mockReturnValue(pending.promise);
    await renderRules();
    const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => run.click());
    const confirm = Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => confirm.click());
    act(() => useManagedScope.getState().setScope({ kind: "roots", roots: ["C:/stale-scope"] }));
    await act(async () => Promise.resolve());
    expect(document.querySelector('[role="status"]')?.textContent).toContain("previous compatibility-field result has expired");
    await act(async () => { pending.resolve(); await pending.promise; await Promise.resolve(); });
    expect(document.querySelector('[role="status"]')?.textContent).toContain("previous compatibility-field result has expired");
    expect(document.querySelector('[role="status"]')?.textContent).not.toContain("Updated 1");
  });

  it("keeps the narrow layout contract on the 1180px boundary", async () => {
    Object.defineProperty(window, "matchMedia", { configurable: true, value: undefined });
    Object.defineProperty(window, "innerWidth", { value: 1179, writable: true, configurable: true });
    await renderRules();
    await act(async () => rowButtons()[0].click());
    expect(document.querySelector('button[aria-label="Back to rules"]')).toBeTruthy();

    await act(async () => root.unmount());
    root = createRoot(document.getElementById("test-root")!);
    Object.defineProperty(window, "innerWidth", { value: 1180, writable: true, configurable: true });
    await renderRules();
    expect(document.querySelector('button[aria-label="Back to rules"]')).toBeNull();
  });

  it("restores focus to each real automation dialog trigger", async () => {
    await renderRules();
    const topCreate = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create rule")!;
    makeFocusable(topCreate);
    topCreate.focus();
    await openManualBuilder(topCreate);
    const cancelNew = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Cancel")!;
    await act(async () => cancelNew.click());
    expect(document.activeElement).toBe(topCreate);

    await act(async () => {
      const firstRow = rowButtons()[0];
      firstRow.click();
    });
    const edit = document.querySelector<HTMLButtonElement>('button[aria-label="Edit rule"]')!;
    makeFocusable(edit);
    edit.focus();
    await act(async () => edit.click());
    const cancelEdit = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Cancel")!;
    await act(async () => cancelEdit.click());
    expect(document.activeElement).toBe(edit);
  });

  it("keeps the Rule Proposal flow out of the default library until chosen", async () => {
    await renderRules();
    expect(document.querySelector("textarea")).toBeNull();
    expect(document.querySelector('[data-metric-strip="true"]')).toBeTruthy();

    const topCreate = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create rule")!;
    await act(async () => topCreate.click());
    expect(document.querySelector('[data-side-sheet="true"]')?.textContent).toContain("Describe with natural language");

    const describe = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Describe with natural language"))!;
    await act(async () => describe.click());
    expect(document.querySelector('[data-side-sheet="true"]')?.textContent).toContain("Describe a rule");
    expect(document.querySelector("textarea")).toBeTruthy();

    await act(async () => document.querySelector<HTMLButtonElement>('button[aria-label="Close"]')!.click());
    expect(document.querySelector("textarea")).toBeNull();
  });

  it("restores focus to the empty-state create trigger", async () => {
    await renderRules({ initialRules: [] });
    const emptyCreate = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create first rule")!;
    makeFocusable(emptyCreate);
    emptyCreate.focus();
    await openManualBuilder(emptyCreate);
    const cancel = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Cancel")!;
    await act(async () => cancel.click());
    expect(document.activeElement).toBe(emptyCreate);
  });

  it("restores the trigger after close, Escape, save, and discarded changes", async () => {
    await renderRules();
    const topCreate = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Create rule")!;
    makeFocusable(topCreate);

    topCreate.focus();
    await openManualBuilder(topCreate);
    await act(async () => document.querySelector<HTMLButtonElement>('button[aria-label="Close"]')!.click());
    expect(document.activeElement).toBe(topCreate);

    topCreate.focus();
    await act(async () => topCreate.click());
    await act(async () => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    expect(document.activeElement).toBe(topCreate);

    topCreate.focus();
    await openManualBuilder(topCreate);
    const [name, value] = Array.from(document.querySelectorAll<HTMLInputElement>('input:not([type="number"])'));
    await act(async () => {
      setInputValue(name, "Saved rule");
      setInputValue(value, "report");
    });
    const save = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent === "Save rule")!;
    await act(async () => save.click());
    expect(document.activeElement).toBe(topCreate);

    topCreate.focus();
    await openManualBuilder(topCreate);
    const dirtyName = Array.from(document.querySelectorAll<HTMLInputElement>('input:not([type="number"])'))[0];
    await act(async () => setInputValue(dirtyName, "Discarded rule"));
    await act(async () => document.querySelector<HTMLButtonElement>('button[aria-label="Close"]')!.click());
    const discard = Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent === "Discard changes")!;
    await act(async () => discard.click());
    await act(async () => { await new Promise<void>((resolve) => requestAnimationFrame(() => resolve())); });
    expect(document.activeElement).toBe(topCreate);
  });

  it("allows two different rules to toggle concurrently and keeps each busy state independent", async () => {
    let resolveA!: () => void;
    let resolveB!: () => void;
    const gateA = new Promise<void>((resolve) => { resolveA = resolve; });
    const gateB = new Promise<void>((resolve) => { resolveB = resolve; });
    const onToggle = vi.fn();
    await renderRules({ toggleGateByRule: { "rule-a": gateA, "rule-b": gateB }, onToggle });
    const switches = () => Array.from(document.querySelectorAll<HTMLButtonElement>('[role="switch"]'));

    await act(async () => {
      switches()[0].click();
      switches()[1].click();
      await Promise.resolve();
    });
    expect(onToggle).toHaveBeenCalledWith("rule-a");
    expect(onToggle).toHaveBeenCalledWith("rule-b");
    expect(switches()[0].disabled).toBe(true);
    expect(switches()[1].disabled).toBe(true);
    expect(switches()[0].getAttribute("aria-busy")).toBe("true");
    expect(switches()[1].getAttribute("aria-busy")).toBe("true");

    await act(async () => { resolveA(); await gateA; await Promise.resolve(); });
    expect(switches()[0].disabled).toBe(false);
    expect(switches()[1].disabled).toBe(true);
    expect(switches()[0].getAttribute("aria-checked")).toBe("false");
    expect(switches()[1].getAttribute("aria-checked")).toBe("true");

    await act(async () => { resolveB(); await gateB; await Promise.resolve(); });
    expect(switches()[1].disabled).toBe(false);
    expect(switches()[1].getAttribute("aria-checked")).toBe("false");
  });

  it("isolates a toggle failure to its own row while another rule remains busy", async () => {
    let resolveB!: () => void;
    const gateB = new Promise<void>((resolve) => { resolveB = resolve; });
    await renderRules({ toggleGateByRule: { "rule-b": gateB }, toggleFailureIds: ["rule-a"] });
    const switches = () => Array.from(document.querySelectorAll<HTMLButtonElement>('[role="switch"]'));

    await act(async () => {
      switches()[0].click();
      switches()[1].click();
      await Promise.resolve();
    });
    expect(document.querySelectorAll('[role="alert"]')).toHaveLength(1);
    expect(document.querySelector('[role="alert"]')?.textContent).toContain("Rule state could not be saved");
    expect(switches()[0].disabled).toBe(false);
    expect(switches()[1].disabled).toBe(true);
    expect(switches()[1].getAttribute("aria-busy")).toBe("true");

    await act(async () => { resolveB(); await gateB; await Promise.resolve(); });
    expect(document.querySelectorAll('[role="alert"]')).toHaveLength(1);
    expect(switches()[0].getAttribute("aria-checked")).toBe("true");
  });

  it.each([2, null])("retains the committed prefix in a partial rule result (batch %s)", async (failedBatch) => {
    vi.spyOn(tauriApi, "executeRulesForScopeV2").mockResolvedValue({
      ...executionResult({ scanned: 502, updated: 500, skipped: 0, needsConfirmation: 0 }),
      partial: { committedLibraryRevision: 17, failedBatch, reason: "test-interruption" }
    });
    await renderRules({ initialRules: [rule("rule-a", "First rule", true)] });
    const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => run.click());
    const confirm = Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => confirm.click());
    const text = document.querySelector('[role="alert"]')?.textContent;
    expect(text).toContain("Committed 500 updates at library revision 17");
    expect(text).toContain(failedBatch == null ? "Final verification failed" : "Batch 2 failed");
  });

  it("passes only durable scope and catalog authority to the manual execution API", async () => {
    const systemRule = { ...rule("system-a", "System rule", true), source: "system" as const };
    const execute = vi.spyOn(tauriApi, "executeRulesForScopeV2").mockResolvedValue(executionResult({ scanned: 1, updated: 1, skipped: 0, needsConfirmation: 0 }));
    await renderRules({ initialRules: [rule("rule-a", "First rule", true), systemRule] });

    const run = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => run.click());
    const confirm = Array.from(document.querySelectorAll<HTMLButtonElement>("[role=alertdialog] button")).find((button) => button.textContent?.includes("Recalculate compatibility policies"))!;
    await act(async () => confirm.click());
    await act(async () => Promise.resolve());
    expect(execute).toHaveBeenCalledWith(
      { kind: "all_enabled_roots" },
      1,
      "all_changed_or_rule_changed",
      true
    );
    expect(execute.mock.calls[0]).toHaveLength(4);
  });
});

function executionResult(summary: {
  scanned: number;
  updated: number;
  skipped: number;
  needsConfirmation: number;
}) {
  return {
    summary,
    catalogRevision: 1,
    classificationVersion: "test-classification-version"
  };
}

function deferred<T>(initial: T) {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((nextResolve) => { resolve = nextResolve; });
  return { promise, resolve: () => resolve(initial) };
}
