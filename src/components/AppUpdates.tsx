import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { tauriApi } from "../api/tauriApi";
import type { AppUpdateStatus } from "../api/windowApi";
import type { Translator } from "../types/ui";

type UpdatePhase = "idle" | "checking" | "installing" | "checkFailed" | "installFailed" | "restarting";

interface Updates {
  enabled: boolean;
  saving: boolean;
  setEnabled: (value: boolean) => void;
  phase: UpdatePhase;
  result: AppUpdateStatus | null;
  check: () => void;
  install: () => void;
}

const UpdatesContext = createContext<Updates | null>(null);
export const useAppUpdates = () => useContext(UpdatesContext);

interface Props {
  children: ReactNode;
  enabled: boolean;
  ready: boolean;
  save: (enabled: boolean) => Promise<unknown>;
  chinese: boolean;
  notify: (message: string) => void;
  t: Translator;
}

export function AppUpdates({ children, enabled, ready, save, chinese, notify, t }: Props) {
  const [phase, setPhase] = useState<UpdatePhase>("idle");
  const [result, setResult] = useState<AppUpdateStatus | null>(null);
  const [saving, setSaving] = useState(false);
  const running = useRef(false);
  const automatic = useRef(false);
  automatic.current = ready && enabled;
  const lastCheck = useRef(0);
  const check = useCallback(async (background = false) => {
    if (!ready || running.current || (background && !automatic.current)) return;
    running.current = true;
    lastCheck.current = Date.now();
    setPhase("checking");
    try {
      const next = await tauriApi.checkAppUpdate();
      if (!background || automatic.current) {
        setResult(next);
        if (background && next.available && next.latest) {
          notify(t("appUpdateNotice").replace("{version}", next.latest));
        }
      }
      setPhase("idle");
    } catch {
      if (!background || automatic.current) {
        setResult(null);
        setPhase("checkFailed");
      } else {
        setPhase("idle");
      }
    } finally {
      running.current = false;
    }
  }, [notify, ready, t]);

  useEffect(() => {
    if (!enabled || !ready) return;
    const day = 24 * 60 * 60 * 1000;
    let timer: number;
    function schedule() {
      window.clearTimeout(timer);
      if (document.hidden) return;
      const remaining = lastCheck.current + day - Date.now();
      timer = window.setTimeout(() => {
        void check(true);
        schedule();
      }, Math.max(10_000, remaining));
    }
    schedule();
    document.addEventListener("visibilitychange", schedule);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", schedule);
    };
  }, [check, enabled, ready]);

  async function install() {
    if (!ready || running.current || !result?.installable || !result.latest) return;
    running.current = true;
    setPhase("installing");
    try {
      // The native command reconfirms the exact version before downloading.
      const accepted = await tauriApi.installAppUpdate(result.latest, chinese);
      setPhase(accepted ? "restarting" : "idle");
    } catch {
      setPhase("installFailed");
    } finally {
      running.current = false;
    }
  }

  async function setEnabled(value: boolean) {
    if (!ready || saving) return;
    setSaving(true);
    try {
      await save(value);
    } catch {
      // useAppSettings reports persistence errors and restores the saved state.
    } finally {
      setSaving(false);
    }
  }

  return (
    <UpdatesContext.Provider value={{ enabled, saving: saving || !ready, setEnabled, phase, result, check: () => void check(), install }}>
      {children}
    </UpdatesContext.Provider>
  );
}
