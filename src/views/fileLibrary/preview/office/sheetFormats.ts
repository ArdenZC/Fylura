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
export function cellText(
  raw: string | undefined,
  kind: string | undefined,
  code: string | undefined,
  epoch1904: boolean
) {
  if (!raw) return raw;
  if (kind === "b") return raw === "1" ? "TRUE" : raw === "0" ? "FALSE" : raw;
  if ((kind && kind !== "n") || !code || raw.length > 28 || !Number.isFinite(+raw)) return raw;
  const value = Number(raw);
  const sections = code.split(";");
  // Recognize currency literals and common positive/negative sections, never
  // evaluate workbook expressions, locale directives or conditional formats.
  const part = (value < 0 ? (sections[1] ?? sections[0]) : sections[0])
    .replace(/^\[Red\]/i, "")
    .replace(/\[\$([$¥￥€£])(?:-[0-9a-f]+)?\]/gi, "$1")
    .replace(/"([$¥￥€£元万% ]+)"/g, "$1")
    .replace(/_.|\* /g, "")
    .trim();
  const decimal = /^(\()?([$¥￥€£]?\s*)((?:#,##)?0(?:\.0{1,6})?)(%?)(\s*[元万€£]?)(\))?$/.exec(part);
  if (decimal && !!decimal[1] === !!decimal[6] && Math.abs(value) < 1e15) {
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
    const prefix = decimal[1] ?? (value < 0 ? "-" : "");
    return prefix + decimal[2] + formatter.format(Math.abs(value)) + decimal[5] + (decimal[6] ?? "");
  }
  const time = /^(\[h\]|hh?):mm(:ss)?( AM\/PM)?$/i.exec(code);
  if (time && value >= 0 && value < 2958466) {
    const unit = time[2] ? 1 : 60;
    const seconds = Math.round((value * 86400) / unit) * unit;
    const hours = Math.floor(seconds / 3600);
    const suffix = time[3] ? (hours % 24 < 12 ? " AM" : " PM") : "";
    const hour = time[1].toLowerCase() === "[h]" ? hours : suffix ? hours % 12 || 12 : hours % 24;
    const pad = (n: number) => String(n).padStart(2, "0");
    return (
      (time[1].length === 2 ? pad(hour) : hour) +
      ":" +
      pad(Math.floor(seconds / 60) % 60) +
      (time[2] ? ":" + pad(seconds % 60) : "") +
      suffix
    );
  }
  const chinese = /^yyyy"年"mm?"月"dd?"日"$/i.test(code);
  if (chinese) code = "yyyy-m-d";
  const date = /^(yyyy|yy)([-/])(mm?)\2(dd?)( h{1,2}:mm(?::ss)?)?$/.exec(code.toLowerCase());
  const us = /^m\/d\/yy( h:mm)?$/i.test(code);
  if ((!date && !us) || value < 0 || value >= 2958466) return raw;
  // The legacy 1900 workbook calendar includes a fictitious leap day.
  const day = Math.floor(value);
  const ms =
    Date.UTC(epoch1904 ? 1904 : 1899, epoch1904 ? 0 : 11, epoch1904 ? 1 : 31) +
    Math.round((value - (!epoch1904 && day > 60 ? 1 : 0)) * 86400000);
  const d = new Date(ms);
  const iso = !epoch1904 && day === 60 ? "1900-02-29" : d.toISOString().slice(0, 10);
  const [y, m, dd] = iso.split("-");
  if (y.length !== 4) return raw;
  const label = us
    ? Number(m) + "/" + Number(dd) + "/" + y.slice(-2)
    : [
        y.slice(-date![1].length),
        date![3].length === 2 ? m : Number(m),
        date![4].length === 2 ? dd : Number(dd),
      ].join(date![2]);
  if (chinese) return y + "年" + Number(m) + "月" + Number(dd) + "日";
  return label + (code.includes(":") ? " " + d.toISOString().slice(11, code.endsWith("ss") ? 19 : 16) : "");
}
