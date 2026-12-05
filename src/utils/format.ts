import type { Language } from "../i18n";

export function formatBytes(bytes: number): string {
  if (!bytes) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  return `${(bytes / 1024 ** index).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

/** Table/status display: no forced trailing .0; values >= 10 round to an integer. */
export function formatBytesCompact(bytes: number): string {
  if (!bytes) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const scaled = bytes / 1024 ** index;
  const rounded = index === 0 || scaled >= 10 ? Math.round(scaled) : Math.round(scaled * 10) / 10;
  return `${Number.isInteger(rounded) ? rounded : rounded.toFixed(1)} ${units[index]}`;
}

/** Date without a clock, matching the inspector's 创建 time row. */
export function formatDateOnly(value: string | number | null, language?: Language): string {
  if (value === null || value === "") return "-";
  const numericValue = typeof value === "number" ? value : /^\d+$/.test(value.trim()) ? Number(value) : Number.NaN;
  const date = Number.isFinite(numericValue)
    ? new Date(numericValue < 1_000_000_000_000 ? numericValue * 1000 : numericValue)
    : new Date(value);
  if (Number.isNaN(date.getTime())) return "-";
  const locale = language === "zh" ? "zh-CN" : language === "en" ? "en-US" : undefined;
  return new Intl.DateTimeFormat(locale, { month: "short", day: "2-digit" }).format(date);
}

export function formatDate(value: string | null, language?: Language): string {
  if (!value) return "-";
  const numericValue = /^\d+$/.test(value.trim()) ? Number(value) : Number.NaN;
  const date = Number.isFinite(numericValue)
    ? new Date(numericValue < 1_000_000_000_000 ? numericValue * 1000 : numericValue)
    : new Date(value);
  if (Number.isNaN(date.getTime())) return "-";
  const locale = language === "zh" ? "zh-CN" : language === "en" ? "en-US" : undefined;
  return new Intl.DateTimeFormat(locale, {
    month: "short",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit"
  }).format(date);
}

export function percent(value: number): string {
  return `${Math.round(value * 100)}%`;
}

function parseDateValue(value: string): Date | null {
  const numericValue = /^\d+$/.test(value.trim()) ? Number(value) : Number.NaN;
  const date = Number.isFinite(numericValue)
    ? new Date(numericValue < 1_000_000_000_000 ? numericValue * 1000 : numericValue)
    : new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
}

/**
 * 列表里的修改时间按「今天 / 昨天 / 周X」相对表达，超过一周回落到日期。
 * 这是 DESIGN-SPEC 5.4 的口径：同一屏里能一眼分出新鲜度。
 */
export function formatRelativeDate(value: string | null, language?: Language): string {
  if (!value) return "-";
  const date = parseDateValue(value);
  if (!date) return "-";
  const startOfDay = (input: Date) => new Date(input.getFullYear(), input.getMonth(), input.getDate());
  const days = Math.round((startOfDay(new Date()).getTime() - startOfDay(date).getTime()) / 86_400_000);
  const clock = `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
  if (days === 0) return `${language === "en" ? "Today" : "今天"} ${clock}`;
  if (days === 1) return `${language === "en" ? "Yesterday" : "昨天"} ${clock}`;
  if (days > 1 && days < 7) {
    const weekday = new Intl.DateTimeFormat(language === "en" ? "en-US" : "zh-CN", { weekday: language === "en" ? "short" : "short" }).format(date);
    return `${weekday} ${clock}`;
  }
  return formatDate(value, language);
}
