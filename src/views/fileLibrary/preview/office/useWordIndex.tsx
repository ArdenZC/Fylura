import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { OfficePartResult } from "../../../../api/previewOfficeWire";
import { WordDocument } from "./WordDocument";
import { WordSequence } from "./WordPages";
import type { ListChanges } from "./wordFlow";
import { wordText } from "./wordSearch";

type Entry = { pages: number; visual: string; plain: string; partial: boolean; parity?: number; changes?: ListChanges };
type Slot = Entry | null | undefined;
type Sample = { index: number; data: OfficePartResult };
export type WordSource = {
  tokens: string[];
  opening: OfficePartResult;
  read?: (token: string, live: () => boolean, background: boolean) => Promise<OfficePartResult | undefined>;
};

function describe(root: HTMLElement, data: OfficePartResult, offset?: number, changes?: ListChanges): Entry {
  const pages = root.getElementsByClassName("zc-word-page").length;
  // Mirror documentBody: discard heading prefixes and trim tab-delimited cells.
  const plain = data.text.split("\n").filter(line => line.trim()).map(line =>
    line.endsWith("\t") ? line.slice(0, -1).split("\t").map(cell => cell.trim()).join("\n")
      : line.replace(/^#{1,3} /, "")
  ).join("\n");
  const alternating = data.office?.pages[0]?.c?.some(node => node.k === "evenAndOddHeaders");
  return {
    pages, plain, visual: pages ? wordText(root) : plain, partial: data.partial,
    changes: pages ? changes : undefined,
    parity: alternating ? (offset ?? 0) % 2 : undefined,
  };
}

// Foreground flows and the single hidden probe share pagination. The probe
// lives outside OfficeAssets so indexing cannot request bitmap resources.
export const WordFlow = memo(function WordFlow({ index, data, offset, total, before, record, fallback, probe }: {
  index: number;
  data: OfficePartResult;
  offset?: number;
  total?: number;
  before?: ListChanges;
  record?: (i: number, entry: Slot) => void;
  fallback?: ReactNode;
  probe?: boolean;
}) {
  const root = useRef<HTMLDivElement>(null);
  const lists = useRef<ListChanges | undefined>(undefined);
  useLayoutEffect(() => {
    if (!record) return;
    // Let WordPages commit its measured table and paragraph splits first.
    let live = true;
    queueMicrotask(() => {
      if (live && root.current) record(index, describe(root.current, data, offset, lists.current));
    });
    return () => { live = false; };
  }, [index, data, offset, before, record]);
  const layout = data.office;
  return (
    <div className={probe ? "zc-word-measure" : "zc-word-flow"} ref={root} aria-hidden={probe} inert={probe}>
      <WordSequence.Provider value={{ offset, total, before, lists }}>
        {layout?.pages[0]?.c?.length ? (
          <WordDocument page={layout.pages[0]} styles={layout.styles} fallback={fallback} />
        ) : fallback}
      </WordSequence.Provider>
    </div>
  );
});

// The parent is keyed by preview, request and version. Keep layouts only for
// the visible window and any explicit jump. The index retains text and counts.
export function useWordIndex(source: WordSource, wanted: number[], searching: boolean) {
  const { tokens, read, opening } = source;
  const [entries, setEntries] = useState<Slot[]>(() => Array(tokens.length).fill(undefined));
  const [sample, setSample] = useState<Sample>();
  const [loaded, setLoaded] = useState(() => new Map<number, OfficePartResult | null>());
  const record = useCallback((i: number, entry: Slot) => {
    setSample(old => old?.index === i ? undefined : old);
    setEntries(old => {
      if (old[i]) return old;
      const next = old.slice();
      let value = entry;
      if (entry) {
        // Repeated headers and table headings can amplify a small XML document.
        const used = old.reduce((n, part) => n + (part ? part.visual.length + part.plain.length : 0), 0);
        const remaining = Math.max(0, 6 * 1024 * 1024 - used);
        if (entry.visual.length + entry.plain.length > remaining) {
          const visual = entry.visual.slice(0, remaining);
          value = { ...entry, visual, plain: entry.plain.slice(0, remaining - visual.length), partial: true };
        }
      }
      next[i] = value;
      // An early jump or retry can reveal the actual odd/even header of a
      // later part, or show a list continued from a previously missing part.
      let previous: ListChanges | undefined;
      let pages = 0;
      for (const [index, part] of next.entries()) {
        if (!part) break;
        if ((part.parity !== undefined && part.parity !== pages % 2) ||
            (part.changes && part.changes.before !== previous)) {
          next[index] = undefined;
          break;
        }
        if (!part.pages) break;
        previous = part.changes ?? previous;
        pages += part.pages;
      }
      return next;
    });
  }, []);

  const sizes: number[] = [];
  const offsets = [0];
  const history: (ListChanges | undefined)[] = [undefined];
  for (const entry of entries) {
    if (!entry?.pages) break;
    history.push(entry.changes ?? history[sizes.length]);
    sizes.push(entry.pages);
    offsets.push(offsets[sizes.length - 1] + entry.pages);
  }
  const total = offsets[tokens.length];
  const part = (i: number) => i === 0 ? opening : entries[i] === null ? null : loaded.get(i);
  const pending = wanted.find(i => part(i) === undefined);
  useLayoutEffect(() => {
    setLoaded(old => old.size && [...old.keys()].some(i => !wanted.includes(i))
      ? new Map([...old].filter(([i]) => wanted.includes(i))) : old);
  }, [wanted]);
  useEffect(() => {
    if (pending === undefined) return;
    let live = true;
    const finish = (data?: OfficePartResult) => {
      if (!live) return;
      if (!data) record(pending, null);
      setLoaded(old => new Map(old).set(pending, data ?? null));
    };
    if (read) void read(tokens[pending], () => live, false).then(finish, () => finish());
    else finish();
    return () => { live = false; };
  }, [pending, read, tokens, record]);

  const next = entries.indexOf(undefined);
  const [started, setStarted] = useState(false);
  useEffect(() => {
    if (started) return;
    const timer = window.setTimeout(() => setStarted(true), searching ? 0 : 500);
    return () => window.clearTimeout(timer);
  }, [started, searching]);
  const mounted = next >= 0 ? part(next) : undefined;
  useEffect(() => {
    if (!started || pending !== undefined || next < 0 || sample) return;
    let live = true;
    const timer = window.setTimeout(async () => {
      try {
        const data = mounted ?? await read?.(tokens[next], () => live, true);
        if (live && data) setSample({ index: next, data });
        else if (live) record(next, null);
      } catch {
        if (live) record(next, null);
      }
    }, searching ? 0 : 32);
    return () => { live = false; window.clearTimeout(timer); };
  }, [started, next, mounted, read, tokens, sample, pending, record, searching]);

  return {
    entries, sizes, offsets, history, total, part, pending, record,
    progress: entries.filter(Boolean).length,
    busy: next >= 0,
    partial: entries.some(entry => entry === null || entry?.partial),
    failed: entries.includes(null),
    retry: (index?: number) => {
      setEntries(entries => entries.map((entry, i) => index === undefined || i === index ? entry ?? undefined : entry));
      setLoaded(old => new Map([...old].filter(([i, data]) => data || (index !== undefined && i !== index))));
    },
    probe: sample ? <WordFlow key={sample.index} {...sample} probe offset={offsets[sample.index]}
      before={history[sample.index]} record={record} /> : null,
  };
}
