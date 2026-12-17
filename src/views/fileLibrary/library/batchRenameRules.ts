import { splitExtension } from "./batchRenameModel";

export const ruleModes = {
  number: "libraryBatchRenameNumberMode",
  prefix: "renamePrefix", suffix: "renameSuffix", replace: "libraryBatchRenameReplaceMode",
  regex: "libraryBatchRenameRegexMode", insert: "renameInsert", remove: "renameRemove",
  slice: "renameSlice", upper: "renameUpper", lower: "renameLower", extension: "renameExtension",
  modifiedAt: "renameModified", createdAt: "renameCreated"
} as const;

export type RuleMode = keyof typeof ruleModes;
export const newRule = (mode: RuleMode = "number") => ({
  mode, text: "", replacement: "", start: "1", width: "2", step: "1", offset: "0", count: "1"
});
export type RenameRule = ReturnType<typeof newRule>;
export type RenameSource = { name: string; isDirectory?: boolean; modifiedAt?: number; createdAt?: number };
export const RULE_LIMIT = 12;

function integer(text: string, min: number, max: number) {
  return /^\d+$/.test(text) && Number(text) >= min && Number(text) <= max;
}

export function ruleError(rule: RenameRule) {
  if (rule.mode === "number" && (!integer(rule.start, 0, 999999999) || !integer(rule.width, 1, 8)
    || !integer(rule.step, 1, 999999))) return "libraryBatchRenameNumberInvalid";
  if (rule.mode === "replace" && !rule.text) return "libraryBatchRenameFindRequired";
  if (rule.mode === "regex") {
    if (!rule.text) return "libraryBatchRenamePatternRequired";
    try { new RegExp(rule.text, "gu"); }
    catch { return "libraryBatchRenamePatternInvalid"; }
  }
  if (["insert", "slice", "remove"].includes(rule.mode) && !integer(rule.offset, 0, 255)) return "renameRange";
  if (["slice", "remove"].includes(rule.mode) && !integer(rule.count, 1, 255)) return "renameRange";
  return null;
}

// Split once so that dots inserted by earlier rules remain part of the stem.
export function applyRules(file: RenameSource, index: number, rules: RenameRule[]) {
  let [stem, extension] = file.isDirectory ? [file.name, ""] : splitExtension(file.name);
  for (const rule of rules) {
    if (stem.length + extension.length > 512) return { error: "libraryBatchRenameNameUnsafe" } as const;
    const { mode, text, replacement } = rule;
    switch (mode) {
      case "number": {
        const ordinal = Number(rule.start) + index * Number(rule.step);
        stem = text + String(ordinal).padStart(Number(rule.width), "0") + " " + stem;
        break;
      }
      case "prefix": stem = text + stem; break;
      case "suffix": stem += text; break;
      case "replace": stem = stem.split(text).join(replacement); break;
      case "regex": stem = stem.replace(new RegExp(text, "gu"), replacement); break;
      case "upper": stem = stem.toUpperCase(); break;
      case "lower": stem = stem.toLowerCase(); break;
      case "insert":
      case "remove":
      case "slice": {
        const chars = Array.from(stem);
        const offset = Number(rule.offset);
        if (mode === "insert") chars.splice(offset, 0, text);
        if (mode === "remove") chars.splice(offset, Number(rule.count));
        stem = (mode === "slice" ? chars.slice(offset, offset + Number(rule.count)) : chars).join("");
        break;
      }
      case "extension":
        if (!file.isDirectory) extension = text && !text.startsWith(".") ? "." + text : text;
        break;
      case "createdAt":
      case "modifiedAt": {
        const stamp = file[mode];
        if (stamp == null || !Number.isFinite(stamp)) return { error: "renameNoDate" } as const;
        const date = new Date(stamp < 1e12 ? stamp * 1000 : stamp);
        if (!Number.isFinite(date.getTime())) return { error: "renameNoDate" } as const;
        stem = date.toISOString().slice(0, 10) + " " + stem;
        break;
      }
    }
  }
  return stem.length + extension.length > 512
    ? { error: "libraryBatchRenameNameUnsafe" } as const
    : { name: stem + extension };
}

export function* renamePages(files: RenameSource[], rules: RenameRule[], signal?: AbortSignal) {
  for (let start = 0; start < files.length && !signal?.aborted; start += 100) {
    yield files.slice(start, start + 100).map((file, i) => applyRules(file, start + i, rules));
  }
}

export type SavedRules = { name: string; rules: RenameRule[] };
export const templateKey = "fylura.files.renameTemplates.v1";
export function readTemplates(): SavedRules[] {
  try {
    const data = JSON.parse(localStorage.getItem(templateKey) ?? "[]");
    if (!Array.isArray(data)) return [];
    return data.slice(0, 20).filter(item => typeof item?.name === "string" && item.name.length <= 60
      && Array.isArray(item.rules) && item.rules.length && item.rules.length <= RULE_LIMIT
      && item.rules.every((rule: RenameRule) => rule && Object.entries(newRule()).every(([key]) => {
        const value = rule[key as keyof RenameRule];
        return typeof value === "string" && value.length <= 120;
      }) && Object.hasOwn(ruleModes, rule.mode) && !ruleError(rule)));
  } catch { return []; }
}
