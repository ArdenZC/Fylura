import type { BrowsePresentationEntry } from "../presentation/contracts";

// A new enumeration issues new opaque refs. Only transfer visible selection
// within one directory. Never pass an old ref or a display path to an action.
export function filteredSelection(previous: readonly BrowsePresentationEntry[], rows: readonly BrowsePresentationEntry[]) {
  const candidates = new Map<string, BrowsePresentationEntry | null>();
  for (const row of previous) candidates.set(row.displayName, candidates.has(row.displayName) ? null : row);
  const matches = new Map<string, string>();
  for (const row of rows) {
    const old = candidates.get(row.displayName);
    if (!old) continue;
    if (matches.has(row.displayName)) {
      matches.delete(row.displayName);
      candidates.set(row.displayName, null);
      continue;
    }
    if (old.isHidden !== row.isHidden || old.entryKind !== row.entryKind || old.size !== row.size ||
        old.modifiedAt !== row.modifiedAt || old.createdAt !== row.createdAt ||
        old.entryRef.browseSessionId !== row.entryRef.browseSessionId) continue;
    matches.set(row.displayName, row.entryRef.entryId);
  }
  return new Set(matches.values());
}

export function invertLoadedSelection(loadedIds: readonly string[], selectedIds: ReadonlySet<string>) {
  const loaded = new Set(loadedIds);
  return new Set([
    ...[...selectedIds].filter((id) => !loaded.has(id)),
    ...loadedIds.filter((id) => !selectedIds.has(id))
  ]);
}

export function mergeMarqueeSelection(
  selectedIds: ReadonlySet<string>,
  intersectingIds: readonly string[],
  additive: boolean
) {
  return additive ? new Set([...selectedIds, ...intersectingIds]) : new Set(intersectingIds);
}
