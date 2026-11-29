import type { Translator } from "../../../types/ui";

/**
 * 文件类型的人类可读名称。
 *
 * 原型（DESIGN-SPEC 5.4）的「类型」列是「压缩包 / Excel / Markdown / PNG」，
 * 不是把扩展名原样吐出来。资料库摘要给了 fileType 时优先用它，否则按扩展名
 * 映射；自然语言类别统一走国际化字典 `t`，不硬编码中文。
 */
const FIXED_BRAND_LABELS: Record<string, string> = {
  xlsx: "Excel",
  xls: "Excel",
  csv: "CSV",
  docx: "Word",
  doc: "Word",
  pages: "Pages",
  key: "Keynote",
  md: "Markdown",
  rtf: "RTF",
  pdf: "PDF",
  png: "PNG",
  jpg: "JPEG",
  jpeg: "JPEG",
  gif: "GIF",
  webp: "WebP",
  svg: "SVG",
  heic: "HEIC",
  json: "JSON",
  html: "HTML",
  css: "CSS",
  ts: "TypeScript",
  tsx: "TypeScript",
  js: "JavaScript",
  jsx: "JavaScript"
};

const TRANSLATED_KIND_KEYS: Record<
  string,
  "fileTypeArchive" | "fileTypePresentation" | "fileTypeText" | "fileTypeVideo" | "fileTypeAudio"
> = {
  zip: "fileTypeArchive",
  rar: "fileTypeArchive",
  "7z": "fileTypeArchive",
  tar: "fileTypeArchive",
  gz: "fileTypeArchive",
  pptx: "fileTypePresentation",
  ppt: "fileTypePresentation",
  txt: "fileTypeText",
  mp4: "fileTypeVideo",
  mov: "fileTypeVideo",
  mkv: "fileTypeVideo",
  mp3: "fileTypeAudio",
  wav: "fileTypeAudio",
  flac: "fileTypeAudio"
};

export function entryTypeLabel(
  entry: { typeHint?: string; extension?: string },
  fallback: string,
  t?: Translator
): string {
  if (entry.typeHint) return entry.typeHint;
  const extension = (entry.extension ?? "").replace(/^\./, "").toLowerCase();
  if (!extension) return fallback;
  const fixed = FIXED_BRAND_LABELS[extension];
  if (fixed) return fixed;
  const key = TRANSLATED_KIND_KEYS[extension];
  if (key && t) return t(key);
  if (key) {
    return key === "fileTypeArchive"
      ? "Archive"
      : key === "fileTypePresentation"
        ? "Presentation"
        : key === "fileTypeText"
          ? "Text"
          : key === "fileTypeVideo"
            ? "Video"
            : "Audio";
  }
  return extension.toUpperCase();
}
