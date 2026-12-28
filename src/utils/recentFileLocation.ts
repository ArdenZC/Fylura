import { compactPath, formatDisplayPath } from "./viewHelpers";

/** A Browse routing hint only. The backend revalidates the requested directory. */
export function recentFileParent(path: string): string | null {
  if (!path || path.includes("\0")) return null;
  const drive = /^(?:\\\\\?\\)?[a-z]:[\\/]/i.exec(path);
  const share = /^(?:\\\\\?\\UNC\\|\\\\|\/\/)[^\\/]+[\\/][^\\/]+[\\/]/i.exec(path);
  const windows = drive || share;
  if (!windows && (!path.startsWith("/") || path.startsWith("//"))) return null;
  const end = windows ? Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) : path.lastIndexOf("/");
  if (end === path.length - 1) return null;
  // Keep the root separator. D: without the slash is relative to the drive's working directory.
  if (end === 0 || (drive && end === drive[0].length - 1)) return path.slice(0, end + 1);
  return path.slice(0, end);
}

export function recentFolderLabel(path: string, maxLength: number) {
  const parent = recentFileParent(path);
  if (!parent) return compactPath(path, maxLength);
  const folder = formatDisplayPath(parent).replaceAll("\\", "/");
  if (folder === "/" || /:\/$/.test(folder)) return formatDisplayPath(parent);
  const cleaned = folder
    .replace(/^[A-Za-z]:\/U3\/Finder\//i, "")
    .replace(/^[A-Za-z]:\/U[0-9]+\//i, "")
    .replace(/^\/mock\/home\//i, "")
    .replace(/^[A-Za-z]:\/Users\/[^/]+\//i, "")
    .replace(/^\/Users\/[^/]+\//i, "");
  const parts = cleaned.split("/").filter(Boolean);
  return compactPath(parts.length ? parts.join(" / ") : folder, maxLength);
}
