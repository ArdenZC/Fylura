import { ChevronLeft, ChevronRight } from "lucide-react";
import { useI18nContext } from "../../../contexts/AppContexts";
import { buttonSubtle, cn } from "../../../utils/tw";
import { usePreviewExperience } from "./PreviewExperienceProvider";

export function PreviewNavigation({ compact = false, beforeMove }: { compact?: boolean; beforeMove?: (direction: "previous" | "next") => void }) {
  const { controller, state } = usePreviewExperience();
  const { t } = useI18nContext();
  if (state.navigation === null) return null;
  const move = (button: HTMLButtonElement, direction: "previous" | "next") => {
    // Both buttons become disabled while the owner advances its cursor.
    // Move focus before the browser can drop it onto the document body.
    button.closest<HTMLElement>("[data-preview-card]")?.focus({ preventScroll: true });
    beforeMove?.(direction);
    void controller.moveSibling(direction).catch(() => false);
  };
  return (
    <div className={cn("zc-quick-preview-navigation", compact && "zc-quick-preview-navigation-compact")} aria-label={t("previewSiblingNavigationLabel")}>
      <button
        type="button"
        className={buttonSubtle}
        aria-label={t("previewPrevious")}
        title={t("previewPrevious")}
        disabled={!state.navigation.previousAvailable || state.navigationBusy}
        aria-keyshortcuts="ArrowLeft"
        data-preview-navigation="previous"
        onClick={event => move(event.currentTarget, "previous")}
      >
        <ChevronLeft size={16} aria-hidden="true" />
        {compact ? null : <span>{t("previewPrevious")}</span>}
      </button>
      <button
        type="button"
        className={buttonSubtle}
        aria-label={t("previewNext")}
        title={t("previewNext")}
        disabled={!state.navigation.nextAvailable || state.navigationBusy}
        aria-keyshortcuts="ArrowRight"
        data-preview-navigation="next"
        onClick={event => move(event.currentTarget, "next")}
      >
        {compact ? null : <span>{t("previewNext")}</span>}
        <ChevronRight size={16} aria-hidden="true" />
      </button>
    </div>
  );
}
