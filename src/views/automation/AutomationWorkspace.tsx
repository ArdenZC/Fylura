import { lazy, Suspense, useEffect, useState } from "react";
import { Plus } from "lucide-react";
import { tauriApi } from "../../api/tauriApi";
import type { ScanRootDto } from "../../api/types";
import { useI18nContext, useNavigationContext, useRulesContext } from "../../contexts/AppContexts";
import { useOrganizationPlanStore } from "../../store/useOrganizationPlanStore";
import { useAppStore } from "../../store/useAppStore";
import type { AutomationIntent } from "../../types/automation";
import { warningSurface } from "../../utils/tw";
import { Button, ConfirmDialog, MetricStrip, PageHeader, panelSurface, pageSurface } from "../shared/ui";
import { AutomationIntentEditor } from "./AutomationIntentEditor";
import { useAutomationIntents } from "./useAutomationIntents";

const RulesView = lazy(() => import("../rules/RulesView").then((module) => ({ default: module.RulesView })));
export function AutomationWorkspace() {
  const { t } = useI18nContext();
  const { setView } = useNavigationContext();
  const { rules } = useRulesContext();
  const automationSurface = useAppStore((state) => state.automationSurface);
  const setAutomationSurface = useAppStore((state) => state.setAutomationSurface);
  const advanced = automationSurface === "advanced-policies";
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
        { label: t("automationEnabledIntents"), value: state.loading || state.error ? "—" : state.intents.filter((intent) => intent.enabled).length },
        { label: t("automationRuleLibrary"), value: rules.filter((rule) => rule.source === "user").length },
        { label: t("automationRecentRuns"), value: state.loading || state.error ? "—" : state.runs.length },
        { label: t("automationExecutionSafety"), value: t("automationNoSilentExecution") }
      ]} />
    </div>}
    {advanced ? <section id="automation-workspace-panel" aria-label={t("automationAdvancedPolicies")} className="min-w-0 space-y-4">
      <p className="max-w-3xl text-sm opacity-70">{t("automationAdvancedPoliciesDescription")}</p>
      <Suspense fallback={<p>{t("loading")}</p>}><RulesView /></Suspense>
    </section> : <section id="automation-workspace-panel" aria-label={t("automationIntents")} className="min-w-0 space-y-5">
      <p className="rounded-[var(--zc-radius-control)] border border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-3 py-2 text-xs text-[var(--zc-text-secondary)]">{t("automationFixedPolicy")}</p>
      {(state.error || openError) && <p role="alert" className={`${warningSurface} rounded-xl p-3`}>{t(openError ? "automationOpenFailed" : state.error === "revision" ? "automationRevisionConflict" : "automationActionFailed")}</p>}
      {state.loading ? <p role="status">{t("loading")}</p> : state.intents.length === 0 ? <div className={`${panelSurface} p-8`}><h2 className="font-semibold">{t("automationIntentEmptyTitle")}</h2><p className="mt-2 text-sm opacity-70">{t("automationEmptyDescription")}</p></div> : <div className="space-y-3">{state.intents.map((intent) => {
        const run = state.runs.find((item) => item.intentId === intent.id);
        const isPending = state.busy === intent.id;
        return <article key={intent.id} className={`${panelSurface} space-y-3 p-4`}>
          <div className="flex flex-wrap justify-between gap-3"><div className="min-w-0"><h2 className="break-words text-lg font-semibold">{intent.title}</h2><p className="text-sm opacity-70">{t(intent.trigger.kind === "schedule" ? "automationScheduled" : intent.trigger.kind === "managed_scope_change" ? "automationFilesChanged" : "automationManual")} · {t(intent.enabled ? "automationIntentEnabled" : "automationIntentPaused")}</p></div>
            <div className="flex flex-wrap gap-2"><Button disabled={Boolean(state.busy)} onClick={() => setEditor(intent)}>{t("automationEditIntent")}</Button><Button disabled={Boolean(state.busy)} onClick={() => void state.toggle(intent)}>{t(intent.enabled ? "automationPause" : "automationEnable")}</Button><Button disabled={Boolean(state.busy)} onClick={() => setArchiving(intent)}>{t("automationArchive")}</Button><Button variant="primary" disabled={!intent.enabled || Boolean(state.busy)} onClick={() => void state.run(intent)}>{t(isPending ? "automationGenerating" : "automationGeneratePlan")}</Button></div>
          </div>
          <p className="text-sm">{t("automationIntentScope")}: {t(intent.scopeQuery.scope.kind === "all_enabled_roots" ? "automationAllRoots" : "automationSelectedRoots")}{intent.scopeQuery.scope.kind === "roots" ? ` (${intent.scopeQuery.scope.scanRootIds.length})` : ""}{intent.scopeQuery.text ? ` · ${intent.scopeQuery.text}` : ""}</p>
          {intent.trigger.kind === "schedule" && intent.enabled && intent.triggerState?.nextDueAt && <p className="text-sm">{t("automationNextSchedule")}: {new Date(intent.triggerState.nextDueAt * 1000).toLocaleString(undefined, { timeZone: intent.trigger.timeZone })} · {intent.trigger.timeZone}</p>}
          {intent.enabled && intent.triggerState?.pendingEventDueAt && <p className="text-sm">{t("automationEventPending")}</p>}
          {intent.triggerState?.lastErrorCode === "automation_resource_deferred" && <p className="text-sm">{t("automationResourceDeferred")}</p>}
          {intent.triggerState?.lastErrorCode === "automation_scope_unavailable" && <p className="text-sm">{t("automationScopeBlocked")}</p>}
          {isPending && <p role="status">{t("automationPendingDescription")}</p>}
          {run && <div className="flex flex-wrap items-center justify-between gap-3 border-t border-black/10 pt-3 dark:border-white/10"><div className="space-y-1"><p className="text-sm font-medium">{t("automationLatestRun")}: {t(run.errorCode === "automation_review_pending" ? "automationReviewPendingSkip" : run.status === "blocked" ? "automationRunBlocked" : run.status === "failed" ? "automationIntentRunFailed" : run.requiresPlanRefresh ? "automationRunAnalysisQueued" : "automationRunReady")}</p><p className="text-sm opacity-70">{t(run.triggerKind === "schedule" ? "automationScheduled" : run.triggerKind === "managed_scope_change" ? "automationFilesChanged" : "automationManual")} · {new Date(run.createdAt * 1000).toLocaleString()} · {t("automationReviewRequired")}</p>
            {run.analysisBlockerCode && <p className="text-sm">{t(run.analysisBlockerCode === "managed_scope_missing" ? "automationManagedScopeMissing" : run.analysisBlockerCode === "automation_analysis_admission_unconfirmed" ? "automationAnalysisUnconfirmed" : "automationAnalysisBlocked")}</p>}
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
