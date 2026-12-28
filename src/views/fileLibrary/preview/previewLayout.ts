import { Archive, File, FileText, Film, Folder, Image, Music, Table } from "lucide-react";
import type { PreviewSourceProjection } from "./previewSource";

// Layout is a hint from the current row. It never chooses a decoder, opens a
// file or resizes the native window when the asynchronous provider responds.
export const previewIcons = {
  folder: Folder, image: Image, video: Film, audio: Music, archive: Archive,
  sheet: Table, pages: FileText, slides: FileText, text: FileText, file: File
};

export type PreviewLayout = keyof typeof previewIcons;

export function previewLayout(
  source: Pick<PreviewSourceProjection, "entryKind" | "displayName" | "extension" | "typeHint"> | null
): PreviewLayout {
  if (source?.entryKind === "directory") return "folder";
  const extension = source?.extension || source?.displayName.match(/\.([^.]+)$/)?.[1] || "";
  const ext = extension.toLowerCase().replace(/^\./, "");
  const type = source?.typeHint?.toLowerCase() ?? "";
  if (type.startsWith("image/") || /^(png|jpe?g|gif|webp|svg|heic|heif|avif|bmp|tiff?|ico)$/.test(ext)) return "image";
  if (type.startsWith("video/") || /^(mp4|m4v|mov|mkv|webm|avi|wmv|flv|mpg|mpeg|ogv|mts|m2ts|3gp)$/.test(ext)) return "video";
  if (type.startsWith("audio/") || /^(mp3|wave?|flac|m4[ab]|aac|ogg|opus|oga|weba|wma|aiff?|alac)$/.test(ext)) return "audio";
  if (/^(zip|gz|tgz|tar|7z|rar|dmg|bz2|xz)$/.test(ext)) return "archive";
  if (/^(xl[st][xm]?|ods|csv|tsv|numbers)$/.test(ext)) return "sheet";
  if (/^(pp[ts][xm]?|pot[xm]?|odp|key)$/.test(ext)) return "slides";
  if (type === "application/pdf" || /^(pdf|do[ct][xm]?|rtf|epub|odt)$/.test(ext)) return "pages";
  if (type.startsWith("text/") || /^(md|txt|x?html?|ini|log|json|xml|ya?ml|toml)$/.test(ext)) return "text";
  return "file";
}
