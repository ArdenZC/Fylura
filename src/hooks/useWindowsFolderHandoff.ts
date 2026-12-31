import { useEffect } from "react";
import { create } from "zustand";
import { tauriApi } from "../api/tauriApi";
import type { WindowsFolderRequest } from "../api/windowApi";
import { useAppStore } from "../store/useAppStore";
import type { FileLibraryExperienceController } from "../views/fileLibrary/fileLibraryExperience";

// Transient only. Do not forward paths to Search, index them or persist them as settings.
const useHandoff = create<{ request: WindowsFolderRequest | null }>(() => ({ request: null }));

export function useWindowsFolderHandoff(active: boolean, failure: string) {
  useEffect(() => {
    if (!active) return;
    let disposed = false;
    let unsubscribe: (() => void) | undefined;
    let waiting: MutationObserver | undefined;
    const stop = useAppStore.subscribe((next, prev) => {
      if (prev.view === "library" && next.view !== "library" && useHandoff.getState().request) {
        useHandoff.setState({ request: null });
      }
    });
    let chain = Promise.resolve();
    const report = () => { if (!disposed) useAppStore.getState().showError(failure); };
    const drain = () => {
      chain = chain.then(async () => {
        if (disposed || useHandoff.getState().request) return;
        // Keep destructive confirmations and the search overlay in front. The
        // inbox retains all pending intents until the active modal is dismissed.
        if (document.documentElement.classList.contains("zc-modal-depth")) {
          if (!waiting) {
            waiting = new MutationObserver(drain);
            waiting.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
          }
          return;
        }
        waiting?.disconnect();
        waiting = undefined;
        const request = await tauriApi.takeWindowsFolderRequest();
        if (!request || disposed) return;
        useAppStore.getState().setView("library");
        // Only one navigation may be active. Win+E brings the workspace
        // forward without consuming a pending folder's turn.
        if (request.path) useHandoff.setState({ request });
        else drain();
      }).catch(report);
    };
    const stopDrain = useHandoff.subscribe((next, previous) => {
      if (previous.request && !next.request && useAppStore.getState().view === "library") drain();
    });
    // Listen before taking the initial request so a warm launch cannot slip between them.
    void tauriApi.onWindowsFolderAvailable(drain).then(remove => {
      if (disposed) remove();
      else unsubscribe = remove;
    }).catch(report).then(drain);
    return () => { disposed = true; waiting?.disconnect(); stopDrain(); stop(); unsubscribe?.(); };
  }, [active, failure]);
}

export function useWindowsFolderTarget(
  owner: Pick<FileLibraryExperienceController, "resume" | "openBrowse">,
  ready: boolean,
  failure: string,
) {
  const request = useHandoff(s => s.request);
  useEffect(() => {
    if (!ready || !request?.path) return;
    const path = request.path;
    let disposed = false;
    const current = () => !disposed && request === useHandoff.getState().request && useAppStore.getState().view === "library";
    void (async () => {
      try {
        await owner.resume();
        if (!current()) return;
        const result = await owner.openBrowse({ platform: "windows", routingHint: path, displayHint: path }, current);
        if (!result && current()) useAppStore.getState().showError(failure);
      } catch {
        if (current()) useAppStore.getState().showError(failure);
      } finally {
        if (current()) useHandoff.setState({ request: null });
      }
    })();
    return () => { disposed = true; };
  }, [owner, ready, request, failure]);
}
