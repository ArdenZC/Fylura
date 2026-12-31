import { useCallback, useEffect, useRef, useState } from "react";
import { tauriApi } from "../../../api/tauriApi";
import type { WindowsFileManagerStatus } from "../../../api/windowApi";
import type { Translator } from "../../../types/ui";
import { SettingsRow } from "../components/SettingsPrimitives";

const hints = {
  unavailable: "windowsManagerUnavailable",
  disabled: "windowsManagerOff",
  enabled: "windowsManagerOn",
  conflict: "windowsManagerConflict",
  partial: "windowsManagerPartial",
  error: "windowsManagerError",
} as const;

export function WindowsFileManagerSetting({ t }: { t: Translator }) {
  const [status, setStatus] = useState<WindowsFileManagerStatus | "error">("unavailable");
  const [pending, setPending] = useState(true);
  const busy = useRef(false);
  const version = useRef(0);
  const update = useCallback(async (enable?: boolean) => {
    if (busy.current) return;
    const generation = ++version.current;
    busy.current = true;
    setPending(true);
    try {
      const result = enable === undefined
        ? await tauriApi.getWindowsFileManagerStatus()
        : await tauriApi.setWindowsFileManager(enable);
      if (version.current === generation) setStatus(result);
    } catch {
      if (version.current === generation) setStatus("error");
    } finally {
      if (version.current === generation) {
        busy.current = false;
        setPending(false);
      }
    }
  }, []);
  useEffect(() => {
    const refresh = () => { void update(); };
    refresh();
    window.addEventListener("focus", refresh);
    return () => {
      version.current++;
      busy.current = false;
      window.removeEventListener("focus", refresh);
    };
  }, [update]);
  const action = status === "disabled" ? "windowsManagerEnable"
    : status === "enabled" ? "windowsManagerRestore"
    : status === "partial" ? "windowsManagerRemove" : "windowsManagerCheck";
  const enable = status === "disabled" ? true : status === "enabled" || status === "partial" ? false : undefined;
  const details = !pending && status !== "enabled" && status !== "disabled";
  return (
    <SettingsRow label={t("windowsManagerLabel")} description={t("windowsManagerDesc")}
      hint={details ? t(hints[status]) : undefined}
      searchKeywords="Explorer Windows Win+E Win E 文件管理器 文件资源管理器 默认打开 替换 资源管理器" controlWidth="wide">
      <div className="flex min-w-0 flex-wrap items-center justify-end gap-2">
        <span id="windows-manager-status" role="status" className={details ? "sr-only" : "text-xs text-[var(--zc-text-secondary)]"}>
          {pending ? t("loading") : t(hints[status])}
        </span>
        {status !== "unavailable" && (
          <button type="button" className="zc-settings-ai-configure" disabled={pending}
            aria-describedby="windows-manager-status" onClick={() => void update(enable)}>
            {t(action)}
          </button>
        )}
      </div>
    </SettingsRow>
  );
}
