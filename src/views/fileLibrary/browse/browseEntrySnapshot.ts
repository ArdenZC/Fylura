import type { BrowseEntryRef } from "../../../types/fileWorkspace";
import type { BrowsePresentationEntry } from "../presentation/contracts";

/** Positions are append-only for one enumeration. Older React snapshots may
 * share the index but can never resolve IDs added after their own last row. */
export function browseEntrySnapshot(
  entries: readonly BrowsePresentationEntry[],
  positions: ReadonlyMap<string, ReadonlyMap<string, number>>
) {
  const length = entries.length;
  const indexOf = (sessionId: string | null, entryId: string | null) => {
    if (sessionId === null || entryId === null) return -1;
    const index = positions.get(sessionId)?.get(entryId);
    return index !== undefined && index < length ? index : -1;
  };
  return { entries, indexOf };
}

export const emptyBrowseSnapshot = browseEntrySnapshot([], new Map());

/** Selected refs follow listing order, even when clicks arrived in reverse. */
export function projectBrowseSelection(
  { entries, indexOf }: ReturnType<typeof browseEntrySnapshot>,
  sessionId: string | null,
  selectedIds: ReadonlySet<string>,
  directory: { sessionId: string; includeHidden: boolean; excludedEntryIds: ReadonlySet<string> } | null
) {
  const refs: BrowseEntryRef[] = [];
  if (directory) {
    const ids = new Set<string>();
    for (const entry of entries) {
      const ref = entry.entryRef;
      if (ref.browseSessionId !== directory.sessionId || (!directory.includeHidden && entry.isHidden)
        || directory.excludedEntryIds.has(ref.entryId)) continue;
      ids.add(ref.entryId);
      refs.push(ref);
    }
    return { ids, refs };
  }
  if (!selectedIds.size || sessionId === null) return { ids: selectedIds, refs };

  // Sort only small sets of positions. A dense selection already needs a
  // linear projection, so walk the rows once without an intermediate filter.
  if (selectedIds.size * Math.log2(selectedIds.size) < entries.length) {
    const positions: number[] = [];
    for (const id of selectedIds) {
      const index = indexOf(sessionId, id);
      if (index >= 0) positions.push(index);
    }
    positions.sort((a, b) => a - b);
    for (const index of positions) refs.push(entries[index].entryRef);
  } else {
    for (const { entryRef } of entries) {
      if (entryRef.browseSessionId === sessionId && selectedIds.has(entryRef.entryId)) refs.push(entryRef);
    }
  }
  return { ids: selectedIds, refs };
}
