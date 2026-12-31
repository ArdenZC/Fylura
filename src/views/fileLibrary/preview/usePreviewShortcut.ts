import { useEffect } from "react";
import { useChromeContext, useSettingsContext } from "../../../contexts/AppContexts";
import { matchesFileShortcut } from "../../../utils/hotkeys";
import { isFileLibraryShortcutExcludedTarget } from "../fileLibraryInteraction";
import { usePane } from "../workbench/PaneContext";

export function usePreviewShortcut(open: (index: number, trigger: HTMLElement) => boolean) {
  const { settings } = useSettingsContext();
  const { platform } = useChromeContext();
  const pane = usePane();
  useEffect(() => {
    if (!settings.previewShortcut || pane && (!pane.focused || !pane.visible)) return;
    const preview = (event: KeyboardEvent) => {
      if (!matchesFileShortcut(event, "previewShortcut", settings, platform) ||
          isFileLibraryShortcutExcludedTarget(event.target) || document.querySelector('[aria-modal="true"]')) return;
      if (event.target instanceof Element && event.target.closest(
        '[role="menu"], [contenteditable]:not([contenteditable="false"])'
      )) return;
      if (document.activeElement instanceof HTMLElement && open(0, document.activeElement)) event.preventDefault();
    };
    window.addEventListener("keydown", preview);
    return () => window.removeEventListener("keydown", preview);
  }, [open, pane, settings, platform]);
}
