export interface FolderSizeEntry {
  entryKind: string;
  size?: number | null;
}

export interface FolderDirectFileSizeInput {
  complete: boolean;
  hasMore: boolean;
  knownCount: number | null;
  loadedCount: number;
  queryText: string | null;
  entryKind: string;
  allEntriesVisible: boolean;
  entries: readonly FolderSizeEntry[];
}

/** Returns only a complete, unfiltered direct-file total; it never recurses. */
export function folderDirectFileSize(input: FolderDirectFileSizeInput): number | null {
  if (!input.complete
    || input.hasMore
    || input.knownCount === null
    || input.loadedCount !== input.knownCount
    || input.queryText !== null
    || input.entryKind !== "all"
    || !input.allEntriesVisible) return null;

  const files = input.entries.filter((entry) => entry.entryKind === "file");
  if (files.some((file) => typeof file.size !== "number" || !Number.isFinite(file.size) || file.size < 0)) return null;
  return files.reduce((total, file) => total + file.size!, 0);
}
