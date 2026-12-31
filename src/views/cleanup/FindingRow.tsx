import { Check, CircleMinus, FileSearch, FolderOpen, RefreshCw, Square } from "lucide-react";
import type { AnalysisFinding, AnalysisFindingEvidence } from "../../types/domain";
import type { Translator } from "../../types/ui";
import { formatBytes } from "../../utils/format";
import { compactPath, displayPathWithoutNamespace } from "../../utils/viewHelpers";
import { isBrowserMockEnabled } from "../../utils/runtimeMode";
import { cn } from "../../utils/tw";
import { Button, ToneBadge, quietText } from "../shared/ui";
import { isFindingSelectable, canRequestCleanupReview, savedCleanupAIAdvice, type CleanupTier } from "./cleanupModel";

export function FindingRow({
  finding,
  selected,
  evidence,
  evidenceExpanded,
  t,
  index,
  virtualized,
  measureElement,
  style,
  onToggle,
  onReveal,
  onToggleEvidence,
  onRevalidate,
  onKeep,
  interactionLocked,
  tierLabel
}: {
  finding: AnalysisFinding;
  selected: boolean;
  evidence?: AnalysisFindingEvidence[];
  evidenceExpanded: boolean;
  t: Translator;
  index: number;
  virtualized: boolean;
  measureElement?: (element: HTMLElement | null) => void;
  style?: { transform: string };
  onToggle: (finding: AnalysisFinding) => void;
  onReveal: (finding: AnalysisFinding) => void;
  onToggleEvidence: (finding: AnalysisFinding) => void;
  onKeep?: (finding: AnalysisFinding) => void;
  onRevalidate: (finding: AnalysisFinding) => void;
  interactionLocked: boolean;
  tierLabel: (tier: string, t: Translator) => string;
}) {
  const isCaution = finding.tier === "caution";
  const selectable = isFindingSelectable(finding);
  const reviewable = canRequestCleanupReview(finding);
  const confidence = finding.confidence === "exact" ? t("storageCleanupConfidenceExact") : finding.confidence === "estimated" ? t("storageCleanupConfidenceEstimated") : t("storageCleanupConfidenceUnknown");
  const category = findingCategoryLabel(finding.category, t);
  const reason = findingReasonLabel(finding.reason, t);
  const aiAdvice = savedCleanupAIAdvice(finding);
  const riskNote = finding.riskNote ? findingRiskLabel(finding.riskNote, t) : null;
  const needsAcknowledgement = reviewable && finding.decision !== "acknowledged";
  const selectionLabel = t(selected ? "storageCleanupSelected" : needsAcknowledgement ? "storageCleanupFindingAcknowledge" : "storageCleanupSelectForTrash");
  const keepLabel = t(finding.decision === "dismissed" ? "cleanupIncludeAgain" : "cleanupKeep");
  return (
    <article
      className={cn(virtualized ? "absolute left-0 top-0" : "relative", "grid w-full gap-1 border-b border-[var(--zc-divider)] px-3 py-1.5", selected && "bg-[var(--zc-surface-selected)]")}
      ref={virtualized ? measureElement : undefined}
      data-index={virtualized ? index : undefined}
      style={virtualized ? style : undefined}
      data-analysis-finding-id={finding.id}
      data-tier={finding.tier}
    >
      <div className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-2 gap-y-1">
        <div>
          {!isCaution && <Button variant={needsAcknowledgement ? "secondary" : "ghost"} size="compact"
            className={needsAcknowledgement ? "max-w-32 whitespace-normal" : "w-8 !px-0"}
            aria-label={selectionLabel} title={selectionLabel}
            disabled={interactionLocked || (!selectable && !needsAcknowledgement)}
            aria-pressed={selected} onClick={() => onToggle(finding)}>
            {selected ? <Check size={15} aria-hidden="true" /> : <Square size={15} aria-hidden="true" />}
            {needsAcknowledgement && selectionLabel}
          </Button>}
          {isCaution && <span className="block w-8" aria-hidden="true" />}
        </div>
        <div className="min-w-0">
          <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
            <strong className="truncate text-[13px] text-[var(--zc-text-primary)]">{finding.title || category}</strong>
            <ToneBadge tone={finding.tier === "safe" ? "success" : finding.tier === "review" ? "warning" : "danger"}>{tierLabel(finding.tier, t)}</ToneBadge>
          </div>
          <p className="truncate text-xs text-[var(--zc-text-secondary)]" title={finding.pathSnapshot ? displayPathWithoutNamespace(finding.pathSnapshot) : undefined}>{finding.pathSnapshot ? compactPath(finding.pathSnapshot, 72) : t("storageCleanupPathUnavailable")}</p>
        </div>
        <div className="flex flex-wrap items-center justify-end gap-x-1" data-cleanup-row-actions>
          <span className="px-1 text-xs tabular-nums text-[var(--zc-text-primary)]">{formatBytes(finding.sizeBytes)}</span>
          <div className="cleanup-finding-tools">
            {finding.pathSnapshot && <Button variant="ghost" size="compact" className="w-8 !px-0"
              title={t("storageCleanupReveal")} aria-label={t("storageCleanupReveal")} onClick={() => onReveal(finding)}><FolderOpen size={14} aria-hidden="true" /></Button>}
            <Button variant="ghost" size="compact" className="w-8 !px-0" aria-expanded={evidenceExpanded}
              title={t("storageCleanupFindingEvidence")} aria-label={t(evidenceExpanded ? "storageCleanupFindingHideEvidence" : "storageCleanupFindingEvidence")}
              onClick={() => onToggleEvidence(finding)}><FileSearch size={14} aria-hidden="true" /></Button>
            {onKeep && !isCaution && <Button variant="ghost" size="compact" className="w-8 !px-0" disabled={interactionLocked}
              title={keepLabel} aria-label={keepLabel} onClick={() => onKeep(finding)}><CircleMinus size={14} aria-hidden="true" /></Button>}
            {finding.status === "stale" && <Button variant="secondary" size="compact" className="w-8 !px-0" disabled={interactionLocked}
              title={t("storageCleanupFindingRecheck")} aria-label={t("storageCleanupFindingRecheck")} onClick={() => onRevalidate(finding)}><RefreshCw size={14} aria-hidden="true" /></Button>}
          </div>
        </div>
        {!evidenceExpanded && <p className="col-start-2 col-end-4 min-w-0 break-words text-xs text-[var(--zc-text-secondary)]" title={riskNote ? `${reason} · ${riskNote}` : reason}>{confidence} · {t("storageCleanupFindingWhy")} · {reason}{riskNote && <span className="text-[var(--zc-warning-text)]"> · {riskNote}</span>}</p>}
        {!evidenceExpanded && aiAdvice && <p className="col-start-2 col-end-4 truncate text-xs text-[var(--zc-text-secondary)]" data-cleanup-ai-advice title={aiAdvice.reason}>{t("cleanupSavedAIAdvice")} · {aiAdvice.reason}</p>}
        {isCaution && <span className="col-start-2 col-end-4 text-xs text-[var(--zc-warning-text)]">{t("storageCleanupCautionHint")}</span>}
      </div>
      {evidenceExpanded && (
        <div className="grid gap-2 rounded-[var(--zc-radius-row)] bg-[var(--zc-surface-subtle)] p-3" data-finding-evidence>
          <div className="grid gap-1 text-sm leading-6 text-[var(--zc-text-secondary)]">
            <span><strong className="font-medium text-[var(--zc-text-primary)]">{t("storageCleanupFindingWhy")}:</strong> {reason}</span>
            {aiAdvice ? <span data-cleanup-ai-advice><strong className="font-medium text-[var(--zc-text-primary)]">{t("cleanupSavedAIAdvice")}:</strong> {aiAdvice.reason}{aiAdvice.riskNote && aiAdvice.riskNote !== finding.riskNote ? ` · ${aiAdvice.riskNote}` : ""}</span> : null}
            {riskNote ? <span className="text-[var(--zc-warning-text)]"><strong className="font-medium">{t("storageCleanupFindingRisk")}:</strong> {riskNote}</span> : null}
          </div>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-[var(--zc-text-secondary)]">
            <span>{t("storageCleanupFindingConfidence")}: {confidence}</span>
            <span>{reviewable ? t("cleanupPendingPreview") : finding.executable ? t("storageCleanupFindingExecutable") : t("storageCleanupFindingBlocked")}</span>
            <span>{category}</span>
          </div>
          <strong className="text-xs font-semibold text-[var(--zc-text-tertiary)]">{t("storageCleanupFindingEvidence")}</strong>
          {evidence?.length ? evidence.map((item) => <div key={item.id} className="text-xs leading-5 text-[var(--zc-text-secondary)]" data-ai-assessment-current={item.evidenceKind === "ai_assessment" ? (item.isCurrentAssessment ? "true" : "false") : undefined} data-ai-assessment-source={item.evidenceKind === "ai_assessment" ? (isBrowserMockEnabled() ? "presentation-fixture" : "backend-authority") : undefined}>{item.evidenceKind === "ai_assessment" ? item.isCurrentAssessment ? t(isBrowserMockEnabled() ? "storageCleanupCurrentAIAssessmentFixture" : "storageCleanupCurrentAIAssessment") : t("storageCleanupHistoricalAIAssessment") : item.evidenceKind}{item.pathSnapshot ? ` · ${compactPath(item.pathSnapshot, 100)}` : ""}</div>) : <span className={quietText}>{t("storageCleanupFindingEvidenceEmpty")}</span>}
        </div>
      )}
    </article>
  );
}

export function tierLabel(tier: string, t: Translator): string {
  if (tier === "safe") return t("storageCleanupSafeTier");
  if (tier === "review") return t("storageCleanupReviewTier");
  return t("storageCleanupCautionTier");
}

export function findingCategoryLabel(category: string, t: Translator): string {
  if (category === "macos_package") return t("storageCleanupMacosPackageCategory");
  if (category === "cloud_item") return t("storageCleanupCloudItemCategory");
  return category;
}

function findingReasonLabel(reason: string, t: Translator): string {
  if (reason === "macos_package_logical_entity") return t("storageCleanupMacosPackageReason");
  if (reason === "cloud_item_not_local_reclaim_deferred") return t("storageCleanupCloudItemReason");
  return reason;
}

function findingRiskLabel(risk: string, t: Translator): string {
  if (risk === "macos_package_cleanup_disabled") return t("storageCleanupMacosPackageRisk");
  if (risk === "cloud_item_not_local_no_reclaim_estimate") return t("storageCleanupCloudItemRisk");
  return risk;
}
