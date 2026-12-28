import { useCallback } from "react";
import { useCommandContext, useI18nContext, useNavigationContext } from "../contexts/AppContexts";
import { useFileLibraryStore } from "../store/useFileLibraryStore";
import { useFileLibraryInspectorStore, useFileLibrarySelectionStore } from "../store/useFileLibraryV2Store";
import type { FileRecord } from "../types/domain";
import { projectAcceptedFileLibraryActivation } from "../utils/fileLibraryActivation";
import { recentFileParent } from "../utils/recentFileLocation";
import { useOptionalFileLibraryExperience } from "../views/fileLibrary/FileLibraryExperienceProvider";

export function useOpenRecentFile() {
  const controller = useOptionalFileLibraryExperience()?.controller;
  const { platform } = useCommandContext();
  const { setView, onError } = useNavigationContext();
  const { t } = useI18nContext();

  return useCallback(async (file: Pick<FileRecord, "id" | "path">) => {
    const routingHint = recentFileParent(file.path);
    if (!controller || !routingHint) {
      onError(t("wbNavigationFailed"));
      return;
    }
    setView("library");
    const { session } = controller.workspace;
    const epoch = session.requestEpoch;
    try {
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
    useFileLibraryStore.getState().setSelectedFileId(file.id);
    projectAcceptedFileLibraryActivation(file.id, {
      setExplicitSelection: useFileLibrarySelectionStore.getState().setExplicit,
      loadDetail: useFileLibraryInspectorStore.getState().loadDetail
    });
  }, [controller, onError, platform, setView, t]);
}
