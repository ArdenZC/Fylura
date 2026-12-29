// Only interpret a small set of numeric display formats. Shared strings,
// formulas without cached results and unknown formats keep their literal text.
export const builtins: Record<number, string> = {
  1: "0",
  2: "0.00",
  3: "#,##0",
  4: "#,##0.00",
  9: "0%",
  10: "0.00%",
  14: "m/d/yy",
  5: '"$"#,##0',
  6: '"$"#,##0',
  7: '"$"#,##0.00',
  8: '"$"#,##0.00',
  18: "h:mm AM/PM",
  19: "h:mm:ss AM/PM",
  20: "h:mm",
  21: "h:mm:ss",
  22: "m/d/yy h:mm",
  46: "[h]:mm:ss",
};
const numberFormats = new Map<string, Intl.NumberFormat>();

type NumericFormat = (value: number, raw: string, epoch1904: boolean) => string;
type FormatCache = Map<string, NumericFormat>;

// Keep workbook literals local to one sheet. Compile only sections we actually encounter.
export function createSheetCellText(epoch1904: boolean) {
  const cache = { positive: new Map<string, NumericFormat>(), negative: new Map<string, NumericFormat>() };
  return (raw: string | undefined, kind: string | undefined, code: string | undefined) =>
    formatCell(raw, kind, code, epoch1904, cache);
}

export function cellText(
  raw: string | undefined,
  kind: string | undefined,
  code: string | undefined,
  epoch1904: boolean
) {
  return formatCell(raw, kind, code, epoch1904);
}

function formatCell(
  raw: string | undefined,
  kind: string | undefined,
  code: string | undefined,
  epoch1904: boolean,
  cache?: { positive: FormatCache; negative: FormatCache }
) {
  if (!raw) return raw;
  if (kind === "b") return raw === "1" ? "TRUE" : raw === "0" ? "FALSE" : raw;
  if ((kind && kind !== "n") || !code || raw.length > 28) return raw;
  const value = Number(raw);
  if (!Number.isFinite(value)) return raw;
  const formats = value < 0 ? cache?.negative : cache?.positive;
  let format = formats?.get(code);
  if (!format) {
    format = compileFormat(code, value < 0);
    formats?.set(code, format);
  }
  return format(value, raw, epoch1904);
}

const literal: NumericFormat = (_, raw) => raw;

function compileFormat(code: string, negative: boolean): NumericFormat {
  const sections = code.split(";", 2);
  // Recognize currency literals and common positive/negative sections, never
  // evaluate workbook expressions, locale directives or conditional formats.
  const part = (negative ? (sections[1] ?? sections[0]) : sections[0])
    .replace(/^\[Red\]/i, "")
    .replace(/\[\$([$¥￥€£])(?:-[0-9a-f]+)?\]/gi, "$1")
    .replace(/"([$¥￥€£元万% ]+)"/g, "$1")
    .replace(/_.|\* /g, "")
    .trim();
  const decimal = /^(\()?([$¥￥€£]?\s*)((?:#,##)?0(?:\.0{1,6})?)(%?)(\s*[元万€£]?)(\))?$/.exec(part);
  if (decimal && !!decimal[1] === !!decimal[6]) {
    const places = decimal[3].split(".")[1]?.length ?? 0;
    const key = decimal[3] + decimal[4];
    let formatter = numberFormats.get(key);
    if (!formatter) {
      formatter = new Intl.NumberFormat("en-US", {
        useGrouping: decimal[3].includes(","),
        minimumFractionDigits: places,
        maximumFractionDigits: places,
        style: decimal[4] ? "percent" : "decimal",
      });
      numberFormats.set(key, formatter);
    }
    const prefix = (decimal[1] ?? (negative ? "-" : "")) + decimal[2];
    const suffix = decimal[5] + (decimal[6] ?? "");
    const format = formatter.format;
    return (value, raw) => (Math.abs(value) < 1e15 ? prefix + format(Math.abs(value)) + suffix : raw);
  }
  if (negative) return literal;
  const time = /^(\[h\]|hh?):mm(:ss)?( AM\/PM)?$/i.exec(code);
  if (time) {
    const unit = time[2] ? 1 : 60;
    const elapsed = time[1].toLowerCase() === "[h]";
    const pad = (n: number) => String(n).padStart(2, "0");
    return (value, raw) => {
      if (value >= 2958466) return raw;
      const seconds = Math.round((value * 86400) / unit) * unit;
      const hours = Math.floor(seconds / 3600);
      const suffix = time[3] ? (hours % 24 < 12 ? " AM" : " PM") : "";
      const hour = elapsed ? hours : suffix ? hours % 12 || 12 : hours % 24;
      return (
        (time[1].length === 2 ? pad(hour) : hour) +
        ":" +
        pad(Math.floor(seconds / 60) % 60) +
        (time[2] ? ":" + pad(seconds % 60) : "") +
        suffix
      );
    };
  }
  return compileDate(code);
}

const base1900 = Date.UTC(1899, 11, 31);
const base1904 = Date.UTC(1904, 0, 1);

function compileDate(code: string): NumericFormat {
  const chinese = /^yyyy"年"mm?"月"dd?"日"$/i.test(code);
  if (chinese) code = "yyyy-m-d";
  const date = /^(yyyy|yy)([-/])(mm?)\2(dd?)( h{1,2}:mm(?::ss)?)?$/.exec(code.toLowerCase());
  const us = /^m\/d\/yy( h:mm)?$/i.test(code);
  if (!date && !us) return literal;
  const timeEnd = code.includes(":") ? (code.endsWith("ss") ? 19 : 16) : 0;
  return (value, raw, epoch1904) => {
    if (value >= 2958466) return raw;
    // The legacy 1900 workbook calendar includes a fictitious leap day.
    const day = Math.floor(value);
    const ms = (epoch1904 ? base1904 : base1900) +
      Math.round((value - (!epoch1904 && day > 60 ? 1 : 0)) * 86400000);
    const timestamp = new Date(ms).toISOString();
    const iso = !epoch1904 && day === 60 ? "1900-02-29" : timestamp.slice(0, 10);
    const [y, m, dd] = iso.split("-");
    if (y.length !== 4) return raw;
    if (chinese) return y + "年" + Number(m) + "月" + Number(dd) + "日";
    const label = us
      ? Number(m) + "/" + Number(dd) + "/" + y.slice(-2)
      : [
          y.slice(-date![1].length),
          date![3].length === 2 ? m : Number(m),
          date![4].length === 2 ? dd : Number(dd),
        ].join(date![2]);
    return label + (timeEnd ? " " + timestamp.slice(11, timeEnd) : "");
  };
}
