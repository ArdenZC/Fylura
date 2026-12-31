import { lazy, useDeferredValue, useEffect, useState } from "react";
import { Plus, ShieldCheck, Zap } from "lucide-react";
import { tauriApi } from "../../api/tauriApi";
import type { ScanRootDto } from "../../api/types";
import { useI18nContext, useNavigationContext, useRulesContext } from "../../contexts/AppContexts";
import { useOrganizationPlanStore } from "../../store/useOrganizationPlanStore";
import { useAppStore } from "../../store/useAppStore";
import type { AutomationIntent } from "../../types/automation";
import { warningSurface } from "../../utils/tw";
import { Button, ConfirmDialog, MetricStrip, PageHeader, ToneBadge, panelSurface, pageSurface } from "../shared/ui";
import { DelayedStatus } from "../shared/DelayedStatus";
import { AutomationIntentEditor } from "./AutomationIntentEditor";
import { useAutomationIntents } from "./useAutomationIntents";

const RulesView = lazy(() => import("../rules/RulesView").then((module) => ({ default: module.RulesView })));
export function AutomationWorkspace() {
  const { t, language } = useI18nContext();
  const { setView } = useNavigationContext();
  const { rules } = useRulesContext();
  const automationSurface = useAppStore((state) => state.automationSurface);
  const setAutomationSurface = useAppStore((state) => state.setAutomationSurface);
  const advanced = useDeferredValue(automationSurface) === "advanced-policies";
  const state = useAutomationIntents();
  const [editor, setEditor] = useState<AutomationIntent | "new" | null>(null);
  const [archiving, setArchiving] = useState<AutomationIntent | null>(null);
  const [roots, setRoots] = useState<ScanRootDto[]>([]);
  const [openError, setOpenError] = useState(false);
  useEffect(() => {
    if (!editor) return;
    let cancelled = false;
    void tauriApi.listScanRoots().then((items) => { if (!cancelled) setRoots(items); }).catch(() => { if (!cancelled) setRoots([]); });
    return () => { cancelled = true; };
  }, [editor]);
  const openPlan = async (planId: string) => {
    setOpenError(false);
    await useOrganizationPlanStore.getState().openPlan(planId);
    const owner = useOrganizationPlanStore.getState();
    if (owner.activePlan?.id === planId && owner.activePlanState === "loaded") setView("organize");
    else setOpenError(true);
  };
  return <div className={`${pageSurface} min-h-0 flex-1 overflow-y-auto`}>
    <PageHeader title={t("automationPrototypeTitle")} description={t("automationIntentDescription")} actions={<>
      {!advanced && <Button variant="ghost" disabled={Boolean(state.busy)} onClick={() => void state.reload()}>{t("automationReload")}</Button>}
      <div className="zc-seg" role="group" aria-label={t("automationWorkspaceNavigationLabel")}>
        <button type="button" aria-pressed={!advanced} aria-controls="automation-workspace-panel" onClick={() => { setEditor(null); setAutomationSurface("intents"); }}>{t("automationIntents")}</button>
        <button type="button" aria-pressed={advanced} aria-controls="automation-workspace-panel" onClick={() => { setEditor(null); setAutomationSurface("advanced-policies"); }}>{t("automationAdvancedPolicies")}</button>
      </div>
      {!advanced && <Button variant="primary" disabled={Boolean(state.busy)} onClick={() => setEditor("new")}><Plus size={14} aria-hidden="true" />{t("automationCreateIntent")}</Button>}
    </>} />
    {!advanced && <div className="v340-kpi mb-3">
      <MetricStrip ariaLabel={t("automationIntentWorkspaceTitle")} items={[
        {
          label: t("automationEnabledIntents"),
          value: state.loading || state.error ? "—" : state.intents.filter((intent) => intent.enabled).length,
          hint: state.loading || state.error ? undefined : t("automationIntentsHint")
            .replace("{total}", String(state.intents.length))
            .replace("{paused}", String(state.intents.filter((intent) => !intent.enabled).length))
        },
        {
          label: t("automationRuleLibrary"),
          value: rules.filter((rule) => rule.source === "user").length,
          hint: t("automationRulesHint").replace("{enabled}", String(rules.filter((rule) => rule.source === "user" && rule.enabled).length))
        },
        {
          label: t("automationRecentRuns"),
          value: state.loading || state.error ? "—" : state.runs.length,
          hint: t("automationReviewHint")
        },
        {
          label: t("automationExecutionSafety"),
          value: t("automationNoSilentExecution"),
          hint: t("automationSafetyHint")
        }
      ]} />
    </div>}
    {advanced ? <section id="automation-workspace-panel" aria-label={t("automationAdvancedPolicies")} className="min-w-0 space-y-4">
      <p className="max-w-3xl text-sm opacity-70">{t("automationAdvancedPoliciesDescription")}</p>
      <RulesView />
    </section> : <section id="automation-workspace-panel" aria-label={t("automationIntents")} className="min-w-0 space-y-3">
      <p className="flex items-start gap-2 rounded-[var(--zc-radius-panel)] border border-[var(--zc-info-border)] bg-[var(--zc-info-soft)] px-3.5 py-2.5 text-xs leading-5 text-[var(--zc-text-secondary)]">
        <ShieldCheck size={15} className="mt-0.5 shrink-0 text-[var(--zc-success-text)]" aria-hidden="true" />
        <span><strong className="font-semibold text-[var(--zc-text-primary)]">{t("automationFixedPolicy")}</strong> · {t("automationPolicyReviewDetail")}</span>
      </p>
      {(state.error || openError) && <p role="alert" className={`${warningSurface} rounded-xl p-3`}>{t(openError ? "automationOpenFailed" : state.error === "revision" ? "automationRevisionConflict" : "automationActionFailed")}</p>}
      {state.loading ? <DelayedStatus>{t("loading")}</DelayedStatus> : state.intents.length === 0 ? <div data-automation-empty className="v340-panel p-7"><span aria-hidden="true" className="mb-3 grid size-9 place-items-center rounded-[10px] border border-[var(--zc-primary-border)] bg-[var(--zc-primary-soft)] text-[var(--zc-primary-text)]"><Zap size={17} strokeWidth={1.75} aria-hidden="true" /></span><h2 className="font-semibold">{t("automationIntentEmptyTitle")}</h2><p className="mt-1.5 text-sm text-[var(--zc-text-secondary)]">{t("automationEmptyDescription")}</p><div className="mt-4"><Button variant="secondary" disabled={Boolean(state.busy)} onClick={() => setEditor("new")}><Plus size={14} aria-hidden="true" />{t("automationCreateFirstIntentAction")}</Button></div></div> : <div className="space-y-2.5">{state.intents.map((intent) => {
        const run = state.runs.find((item) => item.intentId === intent.id);
        const isPending = state.busy === intent.id;
        return <article key={intent.id} className="v340-panel grid gap-2.5 px-4 py-3.5">
          <div className="flex flex-wrap items-start justify-between gap-2">
            <div className="min-w-0 space-y-1">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="break-words text-sm font-semibold">{intent.title}</h2>
                <ToneBadge tone={intent.enabled ? "success" : "slate"}>{t(intent.enabled ? "automationIntentEnabled" : "automationIntentPaused")}</ToneBadge>
              </div>
              <p className="break-words text-xs text-[var(--zc-text-secondary)]">
                {t(intent.trigger.kind === "schedule" ? "automationScheduled" : intent.trigger.kind === "managed_scope_change" ? "automationFilesChanged" : "automationManual")}
                {" · "}{t("automationIntentScope")}{" · "}
                {t(intent.scopeQuery.scope.kind === "all_enabled_roots" ? "automationAllRoots" : "automationSelectedRoots")}
                {intent.scopeQuery.scope.kind === "roots" ? ` (${intent.scopeQuery.scope.scanRootIds.length})` : ""}
                {intent.scopeQuery.text ? ` · ${intent.scopeQuery.text}` : ""}
              </p>
            </div>
            <div className="flex flex-wrap gap-1.5">
              <Button size="compact" disabled={Boolean(state.busy)} onClick={() => setEditor(intent)}>{t("automationEditIntent")}</Button>
              <Button size="compact" disabled={Boolean(state.busy)} onClick={() => void state.toggle(intent)}>{t(intent.enabled ? "automationPause" : "automationEnable")}</Button>
              <Button size="compact" disabled={Boolean(state.busy)} onClick={() => setArchiving(intent)}>{t("automationArchive")}</Button>
              <Button size="compact" variant="secondary" className="text-[var(--zc-primary-text)]" disabled={!intent.enabled || Boolean(state.busy)} onClick={() => void state.run(intent)}>{t(isPending ? "automationGenerating" : "automationGeneratePlan")}</Button>
            </div>
          </div>
          {intent.trigger.kind === "schedule" && intent.enabled && intent.triggerState?.nextDueAt && <p className="text-xs text-[var(--zc-text-secondary)]">{t("automationNextSchedule")} · {new Date(intent.triggerState.nextDueAt * 1000).toLocaleString(language, { timeZone: intent.trigger.timeZone })} · {intent.trigger.timeZone}</p>}
          {intent.enabled && intent.triggerState?.pendingEventDueAt && <p className="text-sm">{t("automationEventPending")}</p>}
          {intent.triggerState?.lastErrorCode === "automation_resource_deferred" && <p className="text-sm">{t("automationResourceDeferred")}</p>}
          {intent.triggerState?.lastErrorCode === "automation_scope_unavailable" && <p className="text-sm">{t("automationScopeBlocked")}</p>}
          {isPending && <p role="status">{t("automationPendingDescription")}</p>}
          {run && <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--zc-divider)] pt-2"><div className="space-y-1"><p className="text-xs font-medium">{t("automationLatestRun")} · {t(run.errorCode === "automation_review_pending" ? "automationReviewPendingSkip" : run.status === "blocked" ? "automationRunBlocked" : run.status === "failed" ? "automationIntentRunFailed" : run.analysisBlockerCode && run.queuedAnalysisCount > 0 ? "automationAnalysisPartial" : run.analysisBlockerCode === "automation_index_pending" ? "automationReviewRequired" : run.requiresPlanRefresh ? "automationRunAnalysisQueued" : "automationRunReady")}{run.queuedAnalysisCount > 0 && ` · ${run.queuedAnalysisCount.toLocaleString()}`}</p><p className="text-xs text-[var(--zc-text-secondary)]">{t(run.triggerKind === "schedule" ? "automationScheduled" : run.triggerKind === "managed_scope_change" ? "automationFilesChanged" : "automationManual")} · {new Date(run.createdAt * 1000).toLocaleString(language)} · {t("automationReviewRequired")}</p>
            {run.analysisBlockerCode && <p className="text-sm">{t(run.analysisBlockerCode === "automation_index_pending" ? "automationIndexPending" : run.analysisBlockerCode === "managed_scope_missing" ? "automationManagedScopeMissing" : run.analysisBlockerCode === "automation_analysis_admission_unconfirmed" ? "automationAnalysisUnconfirmed" : "automationAnalysisBlocked")}</p>}
            {run.errorCode === "automation_scope_unavailable" && <p className="text-sm">{t("automationScopeBlocked")}</p>}
            {run.requiresPlanRefresh && <p className="text-sm opacity-70">{t("automationRefreshInOrganize")}</p>}</div>
            {run.resultPlanId && <Button disabled={Boolean(state.busy)} onClick={() => void openPlan(run.resultPlanId!)}>{t("automationOpenPlan")}</Button>}
          </div>}
        </article>;
      })}</div>}
    </section>}
    {editor && <AutomationIntentEditor intent={editor === "new" ? undefined : editor} roots={roots} t={t} busy={Boolean(state.busy)} onSave={(draft) => state.save(draft, editor === "new" ? undefined : editor)} onClose={() => setEditor(null)} />}
    {archiving && <ConfirmDialog open isProcessing={Boolean(state.busy)} title={t("automationArchive")} description={t("automationArchiveDescription")} confirmLabel={t("automationArchive")} cancelLabel={t("cancel")} onConfirm={() => { void state.archive(archiving).then((saved) => { if (saved) setArchiving(null); }); }} onCancel={() => setArchiving(null)} />}
  </div>;
}
