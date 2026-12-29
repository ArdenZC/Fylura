import { ExternalLink } from "lucide-react";
import { createContext, useContext, useState, type ReactNode } from "react";
import { openPreviewExternal } from "../../../api/fileWorkspaceApi";
import { useI18nContext } from "../../../contexts/AppContexts";
import { buttonSecondary } from "../../../utils/tw";
import type { PreviewExperienceState } from "./previewExperienceController";

// Only the active host supplies an action. Standalone renderers cannot launch files.
export const PreviewFailureAction = createContext<ReactNode>(null);

export function OpenCurrentPreview() {
  return useContext(PreviewFailureAction);
}

export function PreviewOpenExternal({ state }: { state: PreviewExperienceState }) {
  const { t } = useI18nContext();
  const [result, setResult] = useState<"idle" | "opening" | "failed">("idle");
  const { snapshot, source, navigationBusy } = state;
  const version = snapshot?.sourceVersion;
  if (!state.visible || source?.entryKind !== "file" || !version || !snapshot
    || snapshot.previewId !== state.previewId || !["ready", "failed"].includes(snapshot.state)
    || !snapshot.effectiveCapabilities.canOpenExternal || !snapshot.representation?.capabilities.canOpenExternal
    || snapshot.representation.sourceVersion !== version) return null;

  const { previewId, requestId } = snapshot;
  const pending = result === "opening";
  return (
    <div className="zc-preview-external">
      <button type="button" className={buttonSecondary} data-preview-open-external="true"
        disabled={pending || navigationBusy || state.awaitingSibling} aria-busy={pending}
        onClick={() => {
          setResult("opening");
          void openPreviewExternal({ previewId, requestId, sourceVersion: version })
            .then(() => setResult("idle"), () => setResult("failed"));
        }}>
        <ExternalLink size={15} aria-hidden="true" />
        {t("previewOpenExternal")}
      </button>
      {result === "failed" && <span role="alert">{t("previewOpenExternalFailed")}</span>}
    </div>
  );
}
