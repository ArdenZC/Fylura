export type FileLibraryPathPlatform = "windows" | "posix";

export interface FileLibraryPathCrumb {
  label: string;
  /** A routing hint for Browse admission, never a file operation identity. */
  path: string;
}

export function fileLibraryPathPlatform(platform: string): FileLibraryPathPlatform {
  return platform === "win32" || platform === "windows" ? "windows" : "posix";
}

/**
 * Build presentation crumbs without losing the platform root. Windows drive
 * roots and UNC shares are treated as indivisible roots; POSIX keeps `/` as an
 * explicit root crumb. Relative and dot-segment paths are left unresolved.
 */
export function fileLibraryPathCrumbs(path: string, platform: FileLibraryPathPlatform): FileLibraryPathCrumb[] {
  if (platform === "windows") return windowsPathCrumbs(path);
  return posixPathCrumbs(path);
}

/** Browse alone can receive a canonical Windows namespace from Places. Keep
 * that namespace on ancestor admission hints, never on the visible labels.
 * Do not relax normalization for transfers, comparisons or other devices. */
export function browsePathCrumbs(path: string, platform: FileLibraryPathPlatform): FileLibraryPathCrumb[] {
  if (platform !== "windows") return posixPathCrumbs(path);
  const full = path.replaceAll("/", "\\");
  if (!full.startsWith("\\\\?\\")) return windowsPathCrumbs(full);
  const suffix = full.slice(4);
  const share = /^UNC\\/i.test(suffix);
  if (!share && !/^[a-z]:\\/i.test(suffix)) return [];
  const plain = share ? "\\\\" + suffix.slice(4) : suffix;
  const prefix = full.slice(0, share ? 8 : 4);
  return windowsPathCrumbs(plain).map(({ label, path: ancestor }) => ({
    label,
    path: prefix + (share ? ancestor.slice(2) : ancestor)
  }));
}

function windowsPathCrumbs(path: string): FileLibraryPathCrumb[] {
  const normalized = path.replaceAll("/", "\\");
  if (!normalized || normalized.startsWith("\\\\?\\") || normalized.startsWith("\\\\.\\")) return [];

  let root: string;
  let segments: string[];
  let rootLabel: string;
  if (normalized.startsWith("\\\\")) {
    const uncParts = normalized.slice(2).split("\\").filter(Boolean);
    if (uncParts.length < 2 || hasDotSegments(uncParts)) return [];
    rootLabel = `\\\\${uncParts[0]}\\${uncParts[1]}`;
    root = `${rootLabel}\\`;
    segments = uncParts.slice(2);
  } else {
    const drive = normalized.match(/^([A-Za-z]):\\/);
    if (!drive) return [];
    rootLabel = `${drive[1].toUpperCase()}:`;
    root = `${rootLabel}\\`;
    segments = normalized.slice(drive[0].length).split("\\").filter(Boolean);
    if (hasDotSegments(segments)) return [];
  }

  const crumbs: FileLibraryPathCrumb[] = [{ label: rootLabel, path: root }];
  let target = root;
  for (const segment of segments) {
    target = `${target}${target.endsWith("\\") ? "" : "\\"}${segment}`;
    crumbs.push({ label: segment, path: target });
  }
  return crumbs;
}

function posixPathCrumbs(path: string): FileLibraryPathCrumb[] {
  if (!path.startsWith("/")) return [];
  const segments = path.split("/").filter(Boolean);
  if (hasDotSegments(segments)) return [];
  const crumbs: FileLibraryPathCrumb[] = [{ label: "/", path: "/" }];
  let target = "/";
  for (const segment of segments) {
    target = `${target}${target.endsWith("/") ? "" : "/"}${segment}`;
    crumbs.push({ label: segment, path: target });
  }
  return crumbs;
}

function hasDotSegments(segments: readonly string[]) {
  return segments.some((segment) => segment === "." || segment === "..");
}

/** Return a normalized absolute path, or null when its root is ambiguous. */
export function normalizeFileLibraryPath(path: string, platform: FileLibraryPathPlatform): string | null {
  return fileLibraryPathCrumbs(path, platform).at(-1)?.path ?? null;
}

/** Compare display and journal paths for invalidating a view only. Never
 * convert these keys to Browse references or use them to authorize a write. */
export function mutationRefreshKey(path: string, platform: FileLibraryPathPlatform): string | null {
  const hint = platform === "windows"
    ? path.replaceAll("\\", "/")
        .replace(/^\/\/\?\/UNC\//i, "//")
        .replace(/^\/\/\?\/(?=[A-Za-z]:\/)/, "")
    : path;
  return normalizeFileLibraryPath(hint, platform);
}

/** Append actual filesystem entry names to a checked routing hint. */
export function appendFileLibraryPathSegments(
  path: string,
  segments: readonly string[],
  platform: FileLibraryPathPlatform
): string | null {
  let target = normalizeFileLibraryPath(path, platform);
  if (target === null) return null;
  const separator = platform === "windows" ? "\\" : "/";
  for (const segment of segments) {
    if (!segment || segment === "." || segment === ".." || segment.includes(separator)) return null;
    target = `${target}${target.endsWith(separator) ? "" : separator}${segment}`;
    const normalized = normalizeFileLibraryPath(target, platform);
    if (normalized === null) return null;
    target = normalized;
  }
  return target;
}

/**
 * Compare paths conservatively. Separators and trailing separators normalize,
 * but path components keep their case because Windows and macOS volumes can be
 * case-sensitive. Only a Windows drive letter is normalized.
 */
export function sameFileLibraryPath(left: string, right: string, platform: FileLibraryPathPlatform): boolean {
  const normalizedLeft = normalizeFileLibraryPath(left, platform);
  const normalizedRight = normalizeFileLibraryPath(right, platform);
  return normalizedLeft !== null && normalizedLeft === normalizedRight;
}

/** True only for the root itself or a descendant separated by a path boundary. */
export function isFileLibraryPathWithinRoot(path: string, root: string, platform: FileLibraryPathPlatform): boolean {
  const normalizedPath = normalizeFileLibraryPath(path, platform);
  const normalizedRoot = normalizeFileLibraryPath(root, platform);
  if (normalizedPath === null || normalizedRoot === null) return false;
  if (normalizedPath === normalizedRoot) return true;
  const separator = platform === "windows" ? "\\" : "/";
  const boundaryRoot = normalizedRoot.endsWith(separator) ? normalizedRoot : `${normalizedRoot}${separator}`;
  return normalizedPath.startsWith(boundaryRoot);
}

/**
 * Match a path to the most specific known mount/root. Ties are ambiguous and
 * return null; a caller must show unknown capacity rather than guess.
 */
export function mostSpecificFileLibraryRoot<T extends { path: string }>(
  path: string,
  roots: readonly T[],
  platform: FileLibraryPathPlatform
): T | null {
  const matches = roots
    .filter((root) => isFileLibraryPathWithinRoot(path, root.path, platform))
    .map((root) => ({ root, normalized: normalizeFileLibraryPath(root.path, platform)! }))
    .sort((left, right) => right.normalized.length - left.normalized.length);
  if (!matches.length || matches[1]?.normalized.length === matches[0]?.normalized.length) return null;
  const bestMatchLength = matches[0].normalized.length;
  const separator = platform === "windows" ? "\\" : "/";
  const normalizedPath = normalizeFileLibraryPath(path, platform);
  if (normalizedPath === null) return null;
  const foldedPath = normalizeCaseForAmbiguity(normalizedPath, platform);
  const hasUnmatchedMoreSpecificRoot = roots.some((root) => {
    const normalized = normalizeFileLibraryPath(root.path, platform);
    if (normalized === null || normalized.length <= bestMatchLength) return false;
    if (isFileLibraryPathWithinRoot(path, root.path, platform)) return false;
    const foldedRoot = normalizeCaseForAmbiguity(normalized, platform);
    const boundaryRoot = foldedRoot.endsWith(separator) ? foldedRoot : `${foldedRoot}${separator}`;
    return foldedPath === foldedRoot || foldedPath.startsWith(boundaryRoot);
  });
  if (hasUnmatchedMoreSpecificRoot) return null;
  return matches[0].root;
}

function normalizeCaseForAmbiguity(path: string, platform: FileLibraryPathPlatform) {
  const folded = path.toLocaleLowerCase("en-US");
  if (platform !== "windows") return folded;
  return folded.replace(/^([a-z]):/, (_, drive: string) => `${drive.toUpperCase()}:`);
}
