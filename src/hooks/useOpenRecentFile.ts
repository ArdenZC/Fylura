import { useCallback } from "react";
import { useCommandContext, useI18nContext, useNavigationContext } from "../contexts/AppContexts";
import { tauriApi } from "../api/tauriApi";
import { useFileLibraryInspectorStore, useFileLibrarySelectionStore } from "../store/useFileLibraryV2Store";
import { projectAcceptedFileLibraryActivation } from "../utils/fileLibraryActivation";
import { recentFileParent } from "../utils/recentFileLocation";
import { useOptionalFileLibraryExperience } from "../views/fileLibrary/FileLibraryExperienceProvider";

export function useOpenRecentFile() {
  const controller = useOptionalFileLibraryExperience()?.controller;
  const { platform } = useCommandContext();
  const { setView, onError } = useNavigationContext();
  const { t } = useI18nContext();

  return useCallback(async (file: { id: string }) => {
    if (!controller) { onError(t("wbNavigationFailed")); return; }
    setView("library");
    const { session } = controller.workspace;
    const epoch = session.requestEpoch;
    try {
      const detail = await tauriApi.getFileLibraryDetail(file.id);
      if (!session.isEpochCurrent(epoch)) return;
      const routingHint = detail?.id === file.id && !detail.isStale ? recentFileParent(detail.path) : null;
      if (!routingHint) { onError(t("wbNavigationFailed")); return; }
      // On the first visit the provider may still be suspended until React commits the route.
      if (controller.workspace.getState().suspended) await controller.resume();
      if (!session.isEpochCurrent(epoch)) return;
      const opened = await controller.openBrowse({
        platform: platform === "darwin" ? "macos" : "windows",
        routingHint
      });
      if (!opened) {
        if (session.isEpochCurrent(epoch)) onError(t("wbNavigationFailed"));
        return;
      }
    } catch {
      if (session.isEpochCurrent(epoch)) onError(t("wbNavigationFailed"));
      return;
    }
    // The routing lookup predates Browse admission. Let the Inspector load
    // the current detail under its own request epoch after navigation.
    projectAcceptedFileLibraryActivation(file.id, {
      setExplicitSelection: useFileLibrarySelectionStore.getState().setExplicit,
      loadDetail: useFileLibraryInspectorStore.getState().loadDetail
    });
  }, [controller, onError, platform, setView, t]);
}
