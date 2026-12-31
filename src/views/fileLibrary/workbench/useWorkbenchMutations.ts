import { useCallback, useEffect, useRef, useState } from "react";
import { useChromeContext } from "../../../contexts/AppContexts";
import { useOperationQueueStore } from "../../../store/useOperationQueueStore";
import type { PreviewExperienceController } from "../preview/previewExperienceController";
import type { FileWorkbenchModel } from "./workbenchModel";
import { fileLibraryPathPlatform, mutationRefreshKey } from "../pathSemantics";

export function useWorkbenchMutations(model: FileWorkbenchModel) {
  const { platform } = useChromeContext();
  const previews = useRef(new Map<string, PreviewExperienceController>());
  const [mutationEpochs, setMutationEpochs] = useState<Record<string, number>>(
    {},
  );
  const beforeMutation = useCallback(async () => {
    await Promise.all(
      [...previews.current.values()].map((preview) =>
        preview.closeForFileOperation(),
      ),
    );
  }, []);
  const afterMutation = useCallback(
    async (directories: string[]) => {
      // These strings only route projection refresh, never filesystem authorization.
      const pathPlatform = fileLibraryPathPlatform(platform);
      const key = (path: string) => mutationRefreshKey(path, pathPlatform);
      const touched = new Set(directories.map(key).filter((path): path is string => path !== null));
      const affected = model
        .getSnapshot()
        .tabs.flatMap((tab) => tab.panes)
        .filter(
          (pane) => {
            const panePath = key(pane.path);
            return pane.controller.getState().mode === "library"
              || (panePath !== null && touched.has(panePath));
          },
        );
      setMutationEpochs((epochs) => {
        if (!affected.length) return epochs;
        const next = { ...epochs };
        affected.forEach((pane) => {
          next[pane.id] = (next[pane.id] ?? 0) + 1;
        });
        return next;
      });
    },
    [model, platform],
  );
  useEffect(() => useOperationQueueStore.subscribe((state, previous) => {
    const restoredPaths = state.lastRestoreResult === previous.lastRestoreResult ? []
      : state.lastRestoreResult.flatMap((log) => log.restore_status === "restored" ? [log.path_before, log.path_after] : []);
    const cleanupPaths = state.cleanupRestoreResult === previous.cleanupRestoreResult ? []
      : state.cleanupRestoreResult?.logs.flatMap((log) => log.status === "restored" ? [log.originalPath, log.trashPath] : []) ?? [];
    const affected = new Set<string>();
    for (const path of [...restoredPaths, ...cleanupPaths]) {
      const normalized = path.replaceAll("\\", "/");
      const separator = normalized.lastIndexOf("/");
      if (separator >= 0) affected.add(normalized.slice(0, separator + 1));
    }
    if (affected.size > 0) void afterMutation([...affected]);
  }), [afterMutation]);
  return { previews, beforeMutation, afterMutation, mutationEpochs };
}
