import { useEffect, useRef, useState } from "react";
import { openFolderDialog } from "../../utils/openFolderDialog";
import { tauriApi } from "../../api/tauriApi";
import { useOrganizationPlanStore } from "../../store/useOrganizationPlanStore";
import type { Translator } from "../../types/ui";
import { readableError } from "../../utils/viewHelpers";
import { consumeOrganizeScopeHandoff, ORGANIZE_SCOPE_HANDOFF_EVENT } from "../../utils/workspaceHandoff";
import { withOneOffOrganizeSource } from "./oneOffOrganizeSource";

export function useOneOffOrganizeTask(t: Translator, platform: string) {
  function taskError(error: unknown, source = false) {
    const code = readableError(error);
    return t(code.includes("too_large") ? "organizeOneOffTooLarge" : /incomplete|folder_changed/.test(code) ? "organizeOneOffIncomplete" : /source_changed|source_identity/.test(code) ? "organizeOneOffSourceChanged" : source ? "organizeOneOffFolderUnavailable" : "organizeOneOffProviderError");
  }
  const [folderPath, setFolderPath] = useState(() => consumeOrganizeScopeHandoff() ?? "");
  useEffect(() => {
    const pending = consumeOrganizeScopeHandoff();
    if (pending) setFolderPath(pending);
    const onHandoff = (event: Event) => {
      const nextPath = (event as CustomEvent<string>).detail;
      const consumed = consumeOrganizeScopeHandoff() ?? nextPath;
      if (consumed) setFolderPath(consumed);
    };
    window.addEventListener(ORGANIZE_SCOPE_HANDOFF_EVENT, onHandoff);
    return () => window.removeEventListener(ORGANIZE_SCOPE_HANDOFF_EVENT, onHandoff);
  }, []);
  const [reading, setReading] = useState(false);
  const activePlanId = useOrganizationPlanStore((state) => state.activePlan?.id);
  const [consentPlanId, setConsentPlanId] = useState<string | null>(null);
  const consent = Boolean(activePlanId && activePlanId === consentPlanId);
  const setConsent = (allowed: boolean) => setConsentPlanId(allowed ? useOrganizationPlanStore.getState().activePlan?.id ?? null : null);
  const analysisRunning = useRef(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const stop = useRef(false);
  const sourceAbort = useRef<AbortController | null>(null);
  useEffect(() => () => { stop.current = true; sourceAbort.current?.abort(); }, []);

  async function chooseFolder() {
    try {
      const selection = await openFolderDialog({ directory: true, multiple: false, title: t("browseChooseFolderTitle") });
      const path = Array.isArray(selection) ? selection[0] : selection;
      if (path) setFolderPath(path);
    } catch (error) { setError(taskError(error, true)); }
  }

  async function create(title: string) {
    if (sourceAbort.current || !folderPath.trim()) return;
    setReading(true); setError(null); setConsent(false);
    const abort = new AbortController(); sourceAbort.current = abort;
    const folderName = folderPath.trim().replace(/\\/g, "/").split("/").filter(Boolean).at(-1) ?? folderPath.trim();
    try {
      await withOneOffOrganizeSource({ displayHint: folderName, platform: platform === "win32" ? "windows" : "macos", routingHint: folderPath.trim() },
        ({ folder, entries }) => useOrganizationPlanStore.getState().createPlan({
          kind: "one_off", version: 1, sessionId: folder.sessionId, pathRef: folder.rootPathRef, entries: entries.map((entry) => entry.ref)
        }, entries.length, title || folderName), { maxItems: 100, signal: abort.signal });
    } catch (error) {
      if (!abort.signal.aborted) setError(taskError(error, true));
    } finally { sourceAbort.current = null; setReading(false); }
  }

  async function analyze() {
    const plan = useOrganizationPlanStore.getState().activePlan;
    if (!plan || plan.sourceKind !== "one_off" || !consent || analysisRunning.current) return;
    analysisRunning.current = true;
    stop.current = false; setError(null); setProgress({ done: 0, total: 0 });
    try {
      const page = await tauriApi.queryOrganizationPlanItems({ planId: plan.id, pageSize: 100 });
      if (page.hasMore) throw new Error("one_off_folder_too_large");
      const candidates = page.items.filter((item) => item.validity === "needs_analysis" && !item.sourceIsDirSnapshot && item.decision !== "kept");
      setProgress({ done: 0, total: candidates.length });
      const missing = new Set<string>();
      let done = 0;
      for (const item of candidates) {
        if (stop.current || useOrganizationPlanStore.getState().activePlan?.id !== plan.id) break;
        try {
          const result = await useOrganizationPlanStore.getState().analyzeMissing([item.id], true);
          if (result.applied && result.value === 0) missing.add(item.id);
        } catch (error) { setError(taskError(error)); }
        setProgress({ done: ++done, total: candidates.length });
      }
      const stillActive = () => useOrganizationPlanStore.getState().activePlan?.id === plan.id;
      if (!stillActive()) return;
      const refreshed = await useOrganizationPlanStore.getState().refreshPlan();
      if (!refreshed.applied || !stillActive() || !missing.size) return;

      // A zero count can mean a rejected model response or a provider failure.
      // The refreshed items carry the reason. Never display raw provider output.
      const latest = await tauriApi.queryOrganizationPlanItems({ planId: plan.id, pageSize: 100 });
      if (!stillActive()) return;
      const failures = latest.items.filter(item => missing.has(item.id) && item.validity === "needs_analysis");
      if (failures.some(item => item.blockingDetail?.startsWith("managed_ai_"))) {
        setError(t("organizeOneOffInvalidResponse"));
      } else if (failures.length) {
        setError(t("organizeOneOffProviderError"));
      }
    } catch (error) { setError(taskError(error)); }
    finally { analysisRunning.current = false; setProgress(null); }
  }

  return { folderPath, setFolderPath, reading, consent, setConsent, progress, error, chooseFolder, create, analyze,
    cancel: () => { stop.current = true; sourceAbort.current?.abort(); } };
}
