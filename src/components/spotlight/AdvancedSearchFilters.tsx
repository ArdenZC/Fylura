import { useState, type FormEvent, type ReactNode } from "react";
import type { GlobalSearchFilters, GlobalSearchSourceHealth } from "../../types/domain";
import type { Translator } from "../../types/ui";
import { cn, inputSurface } from "../../utils/tw";
import { Button } from "../ui/Button";

type Mode = NonNullable<GlobalSearchFilters["mode"]>;
const examples: Record<Mode, string> = {
  literal: "",
  terms: '2026 "project report"',
  wildcard: "report-*.pdf",
  regex: "^report-[0-9]+",
  boolean: "report OR invoice NOT draft",
  pinyin: "baogao / baog / b告",
  initials: "bg"
};

const control = cn(inputSurface, "w-full min-w-0 min-h-8 h-8 px-2 text-xs");
const units = { B: 1, KiB: 1024, MiB: 1024 ** 2, GiB: 1024 ** 3 };

function Field({ label, children }: { label: string; children: ReactNode }) {
  return <label className="grid min-w-0 gap-1 text-xs font-medium text-[var(--zc-text-secondary)]">{label}{children}</label>;
}

// Construct local calendar boundaries rather than adding 24 hours on a DST transition.
function midnight(value: string, through: boolean) {
  const date = new Date(value + "T00:00:00");
  if (through) date.setDate(date.getDate() + 1);
  return date.getTime() / 1000 - (through ? 1 : 0);
}

function dateInput(value?: number) {
  if (value == null) return "";
  const date = new Date(value * 1000);
  return [date.getFullYear().toString().padStart(4, "0"), ...[date.getMonth() + 1, date.getDate()].map(v => String(v).padStart(2, "0"))].join("-");
}

function ordered(lower?: number, upper?: number) {
  return (lower == null || Number.isSafeInteger(lower))
    && (upper == null || Number.isSafeInteger(upper))
    && (lower == null || upper == null || lower <= upper);
}

export function AdvancedSearchFilters({ t, filters, sources, apply, disabled }: {
  t: Translator;
  filters: GlobalSearchFilters;
  sources: GlobalSearchSourceHealth[];
  apply: (next: GlobalSearchFilters) => void;
  disabled: boolean;
}) {
  const [mode, setMode] = useState<Mode>(filters.mode ?? "literal");
  const [invalid, setInvalid] = useState(false);
  const sizes = [filters.minSize, filters.maxSize].filter((n): n is number => n != null);
  const unit = sizes.length ? [units.GiB, units.MiB, units.KiB, units.B].find(u => sizes.every(n => n % u === 0))! : units.MiB;
  const sourceUnavailable = filters.sourceId && !sources.some(source => source.sourceId === filters.sourceId);
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const read = (key: string) => String(data.get(key) ?? "").trim();
    const next: GlobalSearchFilters = {};
    if (mode !== "literal") next.mode = mode;
    for (const field of ["name", "path", "sourceId"] as const) {
      if (read(field)) next[field] = read(field);
    }
    const extension = read("extension").replace(/^\./, "");
    if (extension) next.extension = extension;
    const kind = read("kind");
    if (kind === "directory" || kind === "file") next.kind = kind;
    for (const field of ["minSize", "maxSize"] as const) {
      if (read(field)) next[field] = Number(read(field)) * Number(read("unit"));
    }
    for (const field of ["modifiedFrom", "modifiedTo", "createdFrom", "createdTo"] as const) {
      if (read(field)) next[field] = midnight(read(field), field.endsWith("To"));
    }
    if (!ordered(next.minSize, next.maxSize) || !ordered(next.modifiedFrom, next.modifiedTo)
      || !ordered(next.createdFrom, next.createdTo)) {
      setInvalid(true);
      return;
    }
    apply(next);
  }

  return (
    <form id="spotlight-filters" aria-label={t("globalSearchFilters")} onSubmit={submit}
      className="border-b border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-4 py-3">
      <fieldset disabled={disabled} className="grid min-w-0 grid-cols-2 gap-x-3 gap-y-2 sm:grid-cols-3">
        <Field label={t("globalSearchFilterMode")}>
          <select name="mode" value={mode} onChange={event => setMode(event.target.value as Mode)} className={control}>
            <option value="literal">{t("globalSearchFilterLiteral")}</option>
            <option value="terms">{t("globalSearchFilterTerms")}</option>
            <option value="wildcard">{t("globalSearchFilterWildcard")}</option>
            <option value="boolean">{t("globalSearchFilterBoolean")}</option>
            <option value="regex">{t("globalSearchFilterRegex")}</option>
            <option value="pinyin">{t("globalSearchFilterPinyin")}</option>
            <option value="initials">{t("globalSearchFilterInitials")}</option>
          </select>
        </Field>
        <Field label={t("globalSearchFilterName")}>
          <input name="name" className={control} maxLength={512} defaultValue={filters.name} />
        </Field>
        <Field label={t("globalSearchFilterExtension")}>
          <input name="extension" className={control} maxLength={64} pattern="\.?[^.\s]+" placeholder="pdf" defaultValue={filters.extension} />
        </Field>
        <Field label={t("globalSearchFilterKind")}>
          <select name="kind" className={control} defaultValue={filters.kind}>
            <option value="">{t("globalSearchFilterAny")}</option>
            <option value="file">{t("spotlightFiles")}</option>
            <option value="directory">{t("spotlightFolders")}</option>
          </select>
        </Field>
        <Field label={t("globalSearchFilterPath")}>
          <input name="path" className={control} maxLength={512} defaultValue={filters.path} />
        </Field>
        <Field label={t("globalSearchFilterSource")}>
          <select name="sourceId" className={control} defaultValue={filters.sourceId}>
            <option value="">{t("globalSearchFilterAllSources")}</option>
            {sourceUnavailable && <option value={filters.sourceId}>{t("globalSearchFilterUnknownSource")}</option>}
            {sources.map(source => <option key={source.sourceId} value={source.sourceId}>{source.sourceId}</option>)}
          </select>
        </Field>
        <Field label={t("globalSearchFilterMin")}>
          <input type="number" name="minSize" min="0" className={control} defaultValue={filters.minSize == null ? "" : filters.minSize / unit} />
        </Field>
        <Field label={t("globalSearchFilterMax")}>
          <input type="number" name="maxSize" min="0" className={control} defaultValue={filters.maxSize == null ? "" : filters.maxSize / unit} />
        </Field>
        <Field label={t("globalSearchFilterUnit")}>
          <select name="unit" className={control} defaultValue={unit}>
            {Object.entries(units).map(([label, multiplier]) => <option key={label} value={multiplier}>{label}</option>)}
          </select>
        </Field>
        <div className="col-span-full grid grid-cols-2 gap-x-3 gap-y-2 sm:grid-cols-4">
          <Field label={t("globalSearchFilterModifiedFrom")}><input type="date" name="modifiedFrom" className={control} defaultValue={dateInput(filters.modifiedFrom)} /></Field>
          <Field label={t("globalSearchFilterModifiedTo")}><input type="date" name="modifiedTo" className={control} defaultValue={dateInput(filters.modifiedTo)} /></Field>
          <Field label={t("globalSearchFilterCreatedFrom")}><input type="date" name="createdFrom" className={control} defaultValue={dateInput(filters.createdFrom)} /></Field>
          <Field label={t("globalSearchFilterCreatedTo")}><input type="date" name="createdTo" className={control} defaultValue={dateInput(filters.createdTo)} /></Field>
        </div>
        <p className="col-span-full text-[11px] text-[var(--zc-text-secondary)]">
          {examples[mode] && <span className="block">{t("globalSearchFilterExample")} <code>{examples[mode]}</code></span>}
          {t("globalSearchFilterHint")}
        </p>
        {invalid && <p className="col-span-full text-xs text-[var(--zc-danger-text)]" role="alert">{t("globalSearchFilterInvalid")}</p>}
        <div className="col-span-full flex flex-wrap justify-end gap-2">
          <Button size="compact" variant="ghost" onClick={() => apply({})}>{t("globalSearchFilterClear")}</Button>
          <Button type="submit" size="compact" variant="primary">{t("globalSearchFilterApply")}</Button>
        </div>
      </fieldset>
    </form>
  );
}
