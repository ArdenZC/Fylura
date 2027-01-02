import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { tauriApi } from "../api/tauriApi";
import { useRulesStore } from "../store/useRulesStore";
import { useAppStore } from "../store/useAppStore";
import type { Translator } from "../types/ui";
import type { Rule, RuleDraftV2 } from "../types/domain";

interface UseRulePersistenceOptions {
  enabled?: boolean;
  isDatabaseReady: boolean;
  hydrateUserRulesFromSQLite: (sqliteRules: Rule[], catalogRevision: number) => void;
  onError: (message: string) => void;
  formatSyncError: () => string;
}

export function useRulePersistence({
  enabled = true,
  isDatabaseReady,
  hydrateUserRulesFromSQLite,
  onError,
  formatSyncError
}: UseRulePersistenceOptions) {
  const hasHydrated = useRef(false);
  const [retryAttempt, setRetryAttempt] = useState(0);

  useEffect(() => {
    if (!enabled || !isDatabaseReady || hasHydrated.current) return;
    let cancelled = false;
    let retryTimer: ReturnType<typeof setTimeout> | undefined;

    async function hydrateRules() {
      try {
        // Every repository write advances the monotonic catalog revision
        // in the same SQLite transaction. Never publish a torn read.
        const before = await tauriApi.getRuleCatalogState();
        if (cancelled) return;
        const sqliteRules = await tauriApi.listUserRulesV2();
        if (cancelled) return;
        const catalog = await tauriApi.getRuleCatalogState();
        if (cancelled) return;
        if (before.revision !== catalog.revision) throw Error("rule_catalog_revision_conflict");
        hydrateUserRulesFromSQLite(sqliteRules, catalog.revision);
        hasHydrated.current = true;
      } catch {
        if (!cancelled) {
          onError(formatSyncError());
          const delay = Math.min(30_000, 1_000 * 2 ** Math.min(retryAttempt, 5));
          retryTimer = setTimeout(() => setRetryAttempt((attempt) => attempt + 1), delay);
        }
      }
    }

    queueMicrotask(() => { if (!cancelled) void hydrateRules(); });
    return () => {
      cancelled = true;
      if (retryTimer) clearTimeout(retryTimer);
    };
  }, [
    enabled,
    formatSyncError,
    hydrateUserRulesFromSQLite,
    isDatabaseReady,
    onError,
    retryAttempt
  ]);
}

export function useRuntimeRules(t: Translator, isSearchMode: boolean) {
  const showError = useAppStore((state) => state.showError);
  const rules = useRulesStore((state) => state.rules);
  const upsertRule = useRulesStore((state) => state.upsertRule);
  const removeUserRule = useRulesStore((state) => state.removeUserRule);
  const hydrateUserRulesFromSQLite = useRulesStore((state) => state.hydrateUserRulesFromSQLite);
  const catalogRevision = useRulesStore((state) => state.catalogRevision);
  const formatRuleSyncError = useCallback(() => t("ruleSyncFailed"), [t]);
  useRulePersistence({
    enabled: !isSearchMode,
    isDatabaseReady: true,
    hydrateUserRulesFromSQLite,
    onError: showError,
    formatSyncError: formatRuleSyncError
  });
  const saveRule = useCallback(async (rule: Rule) => {
    const existing = rules.find((current) => current.id === rule.id);
    const draft = ruleDraftV2(rule);
    const result = existing
      ? await tauriApi.updateUserRuleV2(
        existing.id,
        requireRuleRevision(existing),
        catalogRevision,
        draft
      )
      : await tauriApi.createUserRuleV2(draft, catalogRevision);
    upsertRule(result.rule, result.catalogRevision);
  }, [catalogRevision, rules, upsertRule]);
  const toggleRuleEnabled = useCallback(async (rule: Rule, enabled: boolean) => {
    const result = await tauriApi.setUserRuleEnabledV2(
      rule.id,
      requireRuleRevision(rule),
      catalogRevision,
      enabled
    );
    upsertRule(result.rule, result.catalogRevision);
  }, [catalogRevision, upsertRule]);
  const deleteRule = useCallback(async (rule: Rule) => {
    if (rule.source !== "user") {
      return false;
    }
    const state = await tauriApi.deleteUserRuleV2(
      rule.id,
      requireRuleRevision(rule),
      catalogRevision,
      true
    );
    removeUserRule(rule.id, state.revision);
    return true;
  }, [catalogRevision, removeUserRule]);

  return useMemo(() => ({
    rules,
    saveRule,
    toggleRuleEnabled,
    deleteRule
  }), [deleteRule, rules, saveRule, toggleRuleEnabled]);
}

function requireRuleRevision(rule: Rule) {
  if (!Number.isInteger(rule.revision) || (rule.revision ?? 0) < 1) {
    throw new Error("rule_revision_missing");
  }
  return rule.revision as number;
}

function ruleDraftV2(rule: Rule): RuleDraftV2 {
  return {
    name: rule.name,
    priority: rule.priority,
    weight: rule.weight,
    rootOperator: rule.root_operator === "OR" ? "OR" : "AND",
    groups: rule.groups.map((group) => ({
      operator: group.operator === "OR" ? "OR" : "AND",
      conditions: group.conditions.map((condition) => ({
        field: condition.field as Exclude<typeof condition.field, "unknown">,
        operator: condition.operator as Exclude<typeof condition.operator, "unknown">,
        value: condition.value
      }))
    })),
    action: {
      purpose: rule.action.purpose,
      lifecycle: rule.action.lifecycle,
      context: rule.action.context,
      riskLevel: rule.action.risk_level,
      suggestedAction: rule.action.suggested_action,
      targetTemplate: rule.action.target_template,
      renameTemplate: rule.action.rename_template
    }
  };
}
