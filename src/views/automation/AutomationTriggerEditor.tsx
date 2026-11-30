import type { AutomationTrigger } from "../../types/automation";
import type { Translator } from "../../types/ui";
import { inputSurface } from "../../utils/tw";

const daily = [1, 2, 3, 4, 5, 6, 7];
const weekdays = [1, 2, 3, 4, 5];
export function validAutomationTrigger(trigger: AutomationTrigger) {
  if (trigger.kind !== "schedule") return true;
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(trigger.localTime) || !trigger.weekdays.length) return false;
  try { new Intl.DateTimeFormat("en", { timeZone: trigger.timeZone }).format(0); return true; } catch { return false; }
}

export function AutomationTriggerEditor({ trigger, onChange, disabled, t }: {
  trigger: AutomationTrigger; onChange: (trigger: AutomationTrigger) => void; disabled: boolean; t: Translator;
}) {
  const mode = trigger.kind === "schedule" ? trigger.weekdays.join(",") === daily.join(",") ? "daily" : trigger.weekdays.join(",") === weekdays.join(",") ? "weekdays" : "custom" : "daily";
  const applyKind = (kind: AutomationTrigger["kind"]) => {
    onChange(kind === "schedule" ? { version: 2, kind, timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC", localTime: "09:00", weekdays: [...daily] } : { version: 2, kind });
  };
  const applyDaysMode = (nextMode: string) => {
    if (trigger.kind !== "schedule") return;
    onChange({ ...trigger, weekdays: nextMode === "daily" ? [...daily] : nextMode === "weekdays" ? [...weekdays] : [1] });
  };
  return <fieldset disabled={disabled} className="space-y-3">
    <legend className="text-[13px] font-medium text-[var(--zc-text-primary)]">{t("automationIntentTrigger")}</legend>
    <div className="relative space-y-1.5">
      <span className="block text-xs text-[var(--zc-text-secondary)]">{t("automationTriggerKind")}</span>
      <select tabIndex={-1} aria-hidden="true" className="pointer-events-none absolute h-px w-px overflow-hidden opacity-0" value={trigger.kind} onChange={(event) => applyKind(event.target.value as AutomationTrigger["kind"])}>
        <option value="manual">{t("automationManual")}</option>
        <option value="schedule">{t("automationScheduled")}</option>
        <option value="managed_scope_change">{t("automationFilesChanged")}</option>
      </select>
      <div className="zc-seg" role="group" aria-label={t("automationTriggerKind")}>
        {(["manual", "schedule", "managed_scope_change"] as const).map((kind) => (
          <button key={kind} type="button" disabled={disabled} aria-pressed={trigger.kind === kind} onClick={() => applyKind(kind)}>
            {t(kind === "manual" ? "automationManual" : kind === "schedule" ? "automationScheduled" : "automationFilesChanged")}
          </button>
        ))}
      </div>
    </div>
    {trigger.kind === "schedule" && <div className="space-y-3 rounded-lg border border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] p-3">
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="block space-y-1 text-xs font-medium text-[var(--zc-text-secondary)]">{t("automationScheduleTime")}<input type="time" step={60} required value={trigger.localTime} className={`${inputSurface} block w-full text-sm text-[var(--zc-text-primary)]`} onChange={(event) => onChange({ ...trigger, localTime: event.target.value })} /></label>
        <label className="block space-y-1 text-xs font-medium text-[var(--zc-text-secondary)]">{t("automationScheduleZone")}<input required value={trigger.timeZone} className={`${inputSurface} block w-full text-sm text-[var(--zc-text-primary)]`} onChange={(event) => onChange({ ...trigger, timeZone: event.target.value })} /></label>
      </div>
      <div className="relative space-y-1.5">
        <span className="block text-xs font-medium text-[var(--zc-text-secondary)]">{t("automationScheduleDays")}</span>
        <select tabIndex={-1} aria-hidden="true" value={mode} className="pointer-events-none absolute h-px w-px overflow-hidden opacity-0" onChange={(event) => applyDaysMode(event.target.value)}>
          <option value="daily">{t("automationDaily")}</option><option value="weekdays">{t("automationWeekdays")}</option><option value="custom">{t("automationCustomDays")}</option>
        </select>
        <div className="zc-seg" role="group" aria-label={t("automationScheduleDays")}>
          {(["daily", "weekdays", "custom"] as const).map((dayMode) => (
            <button key={dayMode} type="button" disabled={disabled} aria-pressed={mode === dayMode} onClick={() => applyDaysMode(dayMode)}>
              {t(dayMode === "daily" ? "automationDaily" : dayMode === "weekdays" ? "automationWeekdays" : "automationCustomDays")}
            </button>
          ))}
        </div>
      </div>
      {mode === "custom" && <div className="flex flex-wrap gap-3">{daily.map((day) => <label className="flex items-center gap-1.5 text-xs" key={day}><input type="checkbox" checked={trigger.weekdays.includes(day)} onChange={(event) => onChange({ ...trigger, weekdays: event.target.checked ? [...trigger.weekdays, day].sort((a, b) => a - b) : trigger.weekdays.filter((value) => value !== day) })} />{t((`automationDay${day}`) as Parameters<Translator>[0])}</label>)}</div>}
      {!validAutomationTrigger(trigger) && <p role="alert" className="text-xs text-[var(--zc-danger-text)]">{t("automationInvalidSchedule")}</p>}
      <p className="text-xs text-[var(--zc-text-tertiary)]">{t("automationScheduleHelp")}</p>
    </div>}
    {trigger.kind === "managed_scope_change" && <p className="text-xs text-[var(--zc-text-tertiary)]">{t("automationEventHelp")}</p>}
    {trigger.kind !== "manual" && <p className="text-xs text-[var(--zc-text-tertiary)]">{t("automationAiPermissionHelp")}</p>}
  </fieldset>;
}
