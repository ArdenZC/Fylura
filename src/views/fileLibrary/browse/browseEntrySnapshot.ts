import type { BrowseEntryRef } from "../../../types/fileWorkspace";
import type { BrowsePresentationEntry } from "../presentation/contracts";

// A fresh Array(length) can allocate all the holes up front. Keep the target
// empty and expose only the published prefix, including to native array methods
// (HasProperty), iteration and enumeration. No mutator can reach the blocks.
function rowView(length: number, read: (index: number) => BrowsePresentationEntry): readonly BrowsePresentationEntry[] {
  const indexOf = (key: PropertyKey) => {
    if (typeof key !== "string") return -1;
    const index = Number(key);
    return Number.isInteger(index) && index >= 0 && index < length && String(index) === key ? index : -1;
  };
  return new Proxy<BrowsePresentationEntry[]>([], {
    get(target, key, receiver) {
      if (key === "length") return length;
      const index = indexOf(key);
      return index < 0 ? Reflect.get(target, key, receiver) : read(index);
    },
    has: (target, key) => indexOf(key) >= 0 || Reflect.has(target, key),
    ownKeys: () => [...Array.from({ length }, (_, i) => String(i)), "length"],
    getOwnPropertyDescriptor(target, key) {
      if (key === "length") return { ...Reflect.getOwnPropertyDescriptor(target, key), value: length };
      const index = indexOf(key);
      return index < 0 ? undefined : { configurable: true, enumerable: true, value: read(index) };
    },
    set: () => false,
    defineProperty: () => false,
    deleteProperty: () => false,
    setPrototypeOf: () => false,
    preventExtensions: () => false
  });
}

const BLOCK_SIZE = 256;

/** One writer per enumeration. Only fully adapted pages reach append. */
export function createBrowseRows() {
  const blocks: BrowsePresentationEntry[][] = [];
  const visibleOffsets: number[] = [];
  const read = (index: number) => blocks[Math.floor(index / BLOCK_SIZE)][index % BLOCK_SIZE];
  let length = 0;
  return (rows: readonly BrowsePresentationEntry[]) => {
    for (const row of rows) {
      if (length % BLOCK_SIZE === 0) blocks.push([]);
      blocks[blocks.length - 1].push(row);
      if (!row.isHidden) visibleOffsets.push(length);
      length++;
    }
    const entries = rowView(length, read);
    const visibleLength = visibleOffsets.length;
    const nonHidden = visibleLength === length ? entries : rowView(visibleLength, i => read(visibleOffsets[i]));
    // Snapshot bounds apply to the offset lookup too, even after more appends.
    const visibleIndex = (index: number) => {
      if (index < 0 || index >= entries.length) return -1;
      if (entries === nonHidden) return index;
      let low = 0;
      let high = visibleLength;
      while (low < high) {
        const mid = Math.floor((low + high) / 2);
        if (visibleOffsets[mid] < index) low = mid + 1;
        else high = mid;
      }
      return low < visibleLength && visibleOffsets[low] === index ? low : -1;
    };
    return { entries, nonHidden, visibleIndex };
  };
}

/** Positions are append-only for one enumeration. Older React snapshots may
 * share the index but can never resolve IDs added after their own last row. */
export function browseEntrySnapshot(
  rows: ReturnType<ReturnType<typeof createBrowseRows>>,
  positions: ReadonlyMap<string, ReadonlyMap<string, number>>
) {
  const length = rows.entries.length;
  const indexOf = (sessionId: string | null, entryId: string | null) => {
    if (sessionId === null || entryId === null) return -1;
    const index = positions.get(sessionId)?.get(entryId);
    return index !== undefined && index < length ? index : -1;
  };
  return { ...rows, indexOf };
}

export const emptyBrowseSnapshot = browseEntrySnapshot(createBrowseRows()([]), new Map());

/** Selected refs follow listing order, even when clicks arrived in reverse. */
export function projectBrowseSelection(
  { entries, indexOf }: ReturnType<typeof browseEntrySnapshot>,
  sessionId: string | null,
  selectedIds: ReadonlySet<string>,
  directory: { sessionId: string; includeHidden: boolean; excludedEntryIds: ReadonlySet<string> } | null
) {
  const refs: BrowseEntryRef[] = [];
  const selectedEntries: BrowsePresentationEntry[] = [];
  const select = (entry: BrowsePresentationEntry) => {
    refs.push(entry.entryRef);
    selectedEntries.push(entry);
  };
  if (directory) {
    const ids = new Set<string>();
    for (const entry of entries) {
      const ref = entry.entryRef;
      if (ref.browseSessionId !== directory.sessionId || (!directory.includeHidden && entry.isHidden)
        || directory.excludedEntryIds.has(ref.entryId)) continue;
      ids.add(ref.entryId);
      select(entry);
    }
    return { ids, refs, selectedEntries };
  }
  if (!selectedIds.size || sessionId === null) return { ids: selectedIds, refs, selectedEntries };

  // Sort only small sets of positions. A dense selection already needs a
  // linear projection, so walk the rows once without an intermediate filter.
  if (selectedIds.size * Math.log2(selectedIds.size) < entries.length) {
    const positions: number[] = [];
    for (const id of selectedIds) {
      const index = indexOf(sessionId, id);
      if (index >= 0) positions.push(index);
    }
    positions.sort((a, b) => a - b);
    for (const index of positions) select(entries[index]);
  } else {
    for (const entry of entries) {
      const { entryRef } = entry;
      if (entryRef.browseSessionId === sessionId && selectedIds.has(entryRef.entryId)) select(entry);
    }
  }
  return { ids: selectedIds, refs, selectedEntries };
}
