/**
 * 文件类型的人类可读名称。
 *
 * 原型（DESIGN-SPEC 5.4）的「类型」列是「压缩包 / Excel / Markdown / PNG」，
 * 不是把扩展名原样吐出来。资料库摘要给了 fileType 时优先用它，否则按扩展名
 * 映射，未知扩展名回落到大写后缀。
 */
const TYPE_LABELS: Record<string, string> = {
  zip: "压缩包",
  rar: "压缩包",
  "7z": "压缩包",
  tar: "压缩包",
  gz: "压缩包",
  xlsx: "Excel",
  xls: "Excel",
  csv: "CSV",
  docx: "Word",
  doc: "Word",
  pages: "Pages",
  pptx: "演示文稿",
  ppt: "演示文稿",
  key: "Keynote",
  md: "Markdown",
  txt: "文本",
  rtf: "RTF",
  pdf: "PDF",
  png: "PNG",
  jpg: "JPEG",
  jpeg: "JPEG",
  gif: "GIF",
  webp: "WebP",
  svg: "SVG",
  heic: "HEIC",
  mp4: "视频",
  mov: "视频",
  mkv: "视频",
  mp3: "音频",
  wav: "音频",
  flac: "音频",
  json: "JSON",
  html: "HTML",
  css: "CSS",
  ts: "TypeScript",
  tsx: "TypeScript",
  js: "JavaScript",
  jsx: "JavaScript"
};

export function entryTypeLabel(
  entry: { typeHint?: string; extension?: string },
  fallback: string
): string {
  if (entry.typeHint) return entry.typeHint;
  const extension = (entry.extension ?? "").replace(/^\./, "").toLowerCase();
  if (!extension) return fallback;
  return TYPE_LABELS[extension] ?? extension.toUpperCase();
}
