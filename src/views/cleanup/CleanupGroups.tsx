import type { AnalysisFindingGroup, AnalysisRun } from "../../types/domain";
import type { Translator } from "../../types/ui";
import { formatBytes } from "../../utils/format";
import { resolveReclaimableBytes } from "../../utils/reclaimableBytes";
import { cn } from "../../utils/tw";
import { findingCategoryLabel, tierLabel } from "./FindingRow";
import type { CleanupTier } from "./cleanupModel";

const tiers: CleanupTier[] = ["safe", "review", "caution"];
export function CleanupGroups({ run, groups, active, disabled, onChange, t }: {
  run: AnalysisRun; groups: AnalysisFindingGroup[]; active: CleanupTier; disabled: boolean; onChange: (tier: CleanupTier) => void; t: Translator;
}) {
  return <div role="group" aria-label={t("storageCleanupFindingTabsLabel")} className="zc-cleanup-tier-bar" data-cleanup-groups>
    {tiers.map((tier, index) => {
      const group = groups.find((item) => item.tier === tier);
      const count = group ? group.count - group.excludedCount : (tier === "safe" ? run.safeCount : tier === "review" ? run.reviewCount : run.cautionCount);
      const reclaim = group ? resolveReclaimableBytes({ exact: group.exactReclaimableBytes, potential: group.potentialReclaimableBytes }) : null;
      const categories = group?.categories.slice(0, 2).map((item) => `${findingCategoryLabel(item.category, t)} ${item.count}`).join(" · ");
      const subText = tier === "caution"
        ? t("cleanupNeverExecute")
        : reclaim
          ? `${reclaim.estimated ? "≈ " : ""}${formatBytes(reclaim.bytes)}`
          : "";
      return <button key={tier} type="button" disabled={disabled} aria-pressed={active === tier} aria-label={t("storageCleanupTierTab").replace("{label}", tierLabel(tier, t)).replace("{count}", String(count))} data-cleanup-group-tier={tier}
        title={categories || undefined}
        className={cn("zc-cleanup-tier-pill", active === tier && "is-active")}
        onClick={() => onChange(tier)} onKeyDown={(event) => {
          if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
          event.preventDefault();
          const next = tiers[(index + (event.key === "ArrowRight" ? 1 : 2)) % tiers.length];
          onChange(next);
          event.currentTarget.parentElement?.querySelector<HTMLButtonElement>(`[data-cleanup-group-tier="${next}"]`)?.focus();
        }}>
        <span className={cn("zc-cleanup-tier-dot", `is-${tier}`)} aria-hidden="true" />
        <span className="zc-cleanup-tier-name">{t(tier === "safe" ? "cleanupGroupSafe" : tier === "review" ? "cleanupGroupReview" : "cleanupGroupProtected")}</span>
        <span className="zc-cleanup-tier-count">{count}</span>
        {subText ? <span className="zc-cleanup-tier-sub">{subText}</span> : null}
      </button>;
    })}
  </div>;
}
