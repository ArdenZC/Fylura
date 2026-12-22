import { useCallback, useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { tauriApi } from "../api/tauriApi";
import type { CloseBehavior, View } from "../types/ui";

interface UseWindowBehaviorOptions {
  closeBehavior: CloseBehavior;
  setCloseBehavior: (next: CloseBehavior) => Promise<boolean>;
  lastView: View;
  onError?: (error: unknown) => void;
}

export async function hideToBackground(lastView: View = "scanner", onError?: (error: unknown) => void) {
  try {
    await tauriApi.enterBackground(lastView);
  } catch (error) {
    onError?.(error);
  }
}

export async function quitApp(onError?: (error: unknown) => void) {
  try {
    await tauriApi.quitApp();
  } catch (error) {
    onError?.(error);
  }
}

export function performCloseBehavior(
  behavior: CloseBehavior,
  setCloseChoiceOpen: (open: boolean) => void,
  onError?: (error: unknown) => void,
  lastView: View = "scanner"
) {
  if (behavior === "ask") {
    setCloseChoiceOpen(true);
    return;
  }

  setCloseChoiceOpen(false);
  if (behavior === "minimize") void hideToBackground(lastView, onError);
  if (behavior === "quit") void quitApp(onError);
}

export async function performWindowAction(
  action: "minimize" | "maximize" | "close",
  requestClose: () => void,
  onError?: (error: unknown) => void
) {
  try {
    const win = getCurrentWindow();
    if (action === "minimize") {
      await win.minimize();
    } else if (action === "maximize") {
      const isMax = await win.isMaximized();
      if (isMax) {
        await win.unmaximize();
      } else {
        await win.maximize();
      }
    } else {
      requestClose();
    }
  } catch (error) {
    onError?.(error);
  }
}

// Main window only. A native resize also covers OS shortcuts and titlebar double-clicks.
export function observeMainWindowFrame() {
  if (!isTauri()) return;
  const win = getCurrentWindow();
  const root = document.documentElement;
  let revision = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function sync(request: number) {
    let windowed = false;
    try {
      const [maximized, fullscreen] = await Promise.all([win.isMaximized(), win.isFullscreen()]);
      windowed = !maximized && !fullscreen;
    } catch {
      // Keep the entire viewport painted when native window state is unavailable.
    }
    if (request === revision) root.toggleAttribute("data-main-windowed", windowed);
  }

  function onResize() {
    // Invalidate pending reads immediately and avoid IPC on every step of a drag.
    const request = ++revision;
    clearTimeout(timer);
    timer = setTimeout(() => void sync(request), 50);
  }

  window.addEventListener("resize", onResize);
  void sync(revision);
  return () => {
    revision++;
    clearTimeout(timer);
    window.removeEventListener("resize", onResize);
    root.removeAttribute("data-main-windowed");
  };
}

export function useWindowBehavior({
  closeBehavior,
  setCloseBehavior: persistCloseBehavior,
  lastView,
  onError
}: UseWindowBehaviorOptions) {
  useEffect(observeMainWindowFrame, []);
  const [isCloseChoiceOpen, setIsCloseChoiceOpen] = useState(false);
  const closeBehaviorRef = useRef(closeBehavior);

  // 同步 ref（供 requestClose 使用，避免 stale closure）
  if (closeBehaviorRef.current !== closeBehavior) {
    closeBehaviorRef.current = closeBehavior;
  }

  const setCloseBehavior = useCallback(
    async (next: CloseBehavior) => {
      return persistCloseBehavior(next);
    },
    [persistCloseBehavior]
  );

  const requestClose = useCallback(() => {
    performCloseBehavior(closeBehaviorRef.current, setIsCloseChoiceOpen, onError, lastView);
  }, [lastView, onError]);

  const handleWindowAction = useCallback(
    async (action: "minimize" | "maximize" | "close") => {
      await performWindowAction(action, requestClose, onError);
    },
    [onError, requestClose]
  );

  const resolveCloseChoice = useCallback(
    async (action: "minimize" | "quit", remember: boolean) => {
      if (remember) await setCloseBehavior(action);
      setIsCloseChoiceOpen(false);
      if (action === "quit") void quitApp(onError);
      if (action === "minimize") void hideToBackground(lastView, onError);
    },
    [lastView, onError, setCloseBehavior]
  );

  return {
    closeBehavior,
    setCloseBehavior,
    isCloseChoiceOpen,
    onCancelCloseChoice: () => setIsCloseChoiceOpen(false),
    handleWindowAction,
    requestClose,
    resolveCloseChoice
  };
}
