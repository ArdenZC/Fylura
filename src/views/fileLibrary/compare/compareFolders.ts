import type { BrowsePresentationEntry } from "../presentation/contracts";
export type Difference = "left" | "right" | "different" | "same" | "directory" | "unknown" | "conflict";
export interface ComparisonRow {
  key: string;
  name: string;
  left?: BrowsePresentationEntry;
  right?: BrowsePresentationEntry;
  status: Difference;
  rootObservation?: ({ kind: string; size?: number; modifiedAt?: number; materialization?: string } | undefined)[];
}
/** Exact names are deliberate: neither OS name nor display path proves a volume's case rules. */
type Ambiguity = boolean | 2; // false for distinct, true for repeated display, 2 for equivalent spellings
export function* pairNames(left: readonly string[], right: readonly string[]): Generator<[number, number, Ambiguity] | null> {
  // Most names occur at most once per side. Allocate index lists only for collisions.
  type Indices = number | number[];
  const groups = new Map<string, [Indices, Indices]>();
  const spellings = new Map<string, string | null>();
  const folded = (name: string) => name.toLowerCase().normalize("NFC");
  let steps = 0;
  for (const [side, entries] of [left, right].entries()) {
    for (let i = 0; i < entries.length; i++) {
      if (++steps % 2048 === 0) yield null;
      const name = entries[i];
      const key = folded(name);
      if (!spellings.has(key)) spellings.set(key, name);
      else if (spellings.get(key) !== name) spellings.set(key, null);
      let group = groups.get(name);
      if (!group) { group = [-1, -1]; groups.set(name, group); }
      const previous = group[side];
      if (typeof previous === "number") group[side] = previous === -1 ? i : [previous, i];
      else previous.push(i);
    }
  }
  for (const [name, [a, b]] of groups) {
    if (typeof a === "number" && typeof b === "number") {
      yield [a, b, spellings.get(folded(name)) === null ? 2 : false];
      continue;
    }
    for (const i of typeof a === "number" ? [a] : a) if (i !== -1) yield [i, -1, true];
    for (const j of typeof b === "number" ? [b] : b) if (j !== -1) yield [-1, j, true];
  }
}

export function pairRow(a: BrowsePresentationEntry | undefined, b: BrowsePresentationEntry | undefined,
  ambiguous: Ambiguity, modified: boolean): ComparisonRow {
  const name = (a ?? b)!.displayName;
  const status: Difference = ambiguous === 2 ? "conflict" : ambiguous ? "unknown" : !a ? "right" : !b ? "left"
    : a.entryKind !== b.entryKind ? "different"
    : a.entryKind === "directory" ? "directory"
    : a.size === undefined || b.size === undefined || modified && (a.modifiedAt === undefined || b.modifiedAt === undefined) ? "unknown"
    : a.size !== b.size || modified && a.modifiedAt !== b.modifiedAt ? "different" : "same";
  const key = ambiguous ? JSON.stringify([a ? "left" : "right", (a ?? b)!.entryRef.entryId]) : JSON.stringify([name]);
  return { key, name, left: a, right: b, status };
}

function* groupFolders(left: readonly BrowsePresentationEntry[], right: readonly BrowsePresentationEntry[], modified = true): Generator<void, ComparisonRow[]> {
  const rows: ComparisonRow[] = [];
  const pairs = pairNames(left.map(entry => entry.displayName), right.map(entry => entry.displayName));
  for (const pair of pairs) {
    if (!pair) { yield; continue; }
    rows.push(pairRow(left[pair[0]], right[pair[1]], pair[2], modified));
    if (rows.length % 2048 === 0) yield;
  }
  return rows;
}

export function compareFolders(...args: Parameters<typeof groupFolders>) {
  const iterator = groupFolders(...args);
  for (;;) {
    const step = iterator.next();
    if (step.done) return step.value;
  }
}

/** Yield between bounded chunks, without cloning pane entries or sending display paths to a worker. */
export async function compareInTurns(signal: AbortSignal, ...args: Parameters<typeof groupFolders>) {
  const iterator = groupFolders(...args);
  for (;;) {
    signal.throwIfAborted();
    const step = iterator.next();
    if (step.done) return step.value;
    await new Promise<void>((resume) => setTimeout(resume, 0));
  }
}
