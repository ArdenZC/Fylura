import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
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
  current?: OfficePartResult;
  displayed: number;
  pending: boolean;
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

// Measure a single part with the same document width and pagination as the
// foreground. No OfficeAssets provider, so this cannot request image bytes.
function Measure({ sample, offset, before, record }: {
  sample: Sample;
  offset?: number;
  before?: ListChanges;
  record: (i: number, entry: Slot) => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const lists = useRef<ListChanges | undefined>(undefined);
  useLayoutEffect(() => {
    // Let WordPages commit its measured table and paragraph splits first.
    let live = true;
    queueMicrotask(() => {
      if (live && root.current) record(sample.index, describe(root.current, sample.data, offset, lists.current));
    });
    return () => { live = false; };
  }, [sample, offset, before, record]);
  const layout = sample.data.office;
  return (
    <div className="zc-word-measure" ref={root} aria-hidden="true" inert>
      <WordSequence.Provider value={{ offset, before, lists }}>
        {layout?.pages[0]?.c?.length ? (
          <WordDocument page={layout.pages[0]} styles={layout.styles} fallback={null} />
        ) : null}
      </WordSequence.Provider>
    </div>
  );
}

// The parent is keyed by preview, request and version. Keep only text and
// measured counts, never an unbounded collection of page layouts or bitmaps.
export function useWordIndex(
  source: WordSource, body: RefObject<HTMLDivElement | null>, plain: boolean, searching: boolean
) {
  const { tokens, read, opening, current, displayed, pending } = source;
  const [entries, setEntries] = useState<Slot[]>(() => Array(tokens.length).fill(undefined));
  const [sample, setSample] = useState<Sample>();
  const lists = useRef<ListChanges | undefined>(undefined);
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
  const before = history[displayed];
  const offset = offsets[displayed];
  const total = offsets[tokens.length];
  const missing = !entries[displayed];
  useLayoutEffect(() => {
    if (!missing || !current || pending || plain) return;
    let live = true;
    queueMicrotask(() => {
      if (live && body.current) record(displayed, describe(body.current, current, offset, lists.current));
    });
    return () => { live = false; };
  }, [displayed, offset, before, current, missing, pending, plain, body, record]);

  const next = entries.indexOf(undefined);
  const [started, setStarted] = useState(false);
  useEffect(() => {
    if (started || pending) return;
    const timer = window.setTimeout(() => setStarted(true), searching ? 0 : 500);
    return () => window.clearTimeout(timer);
  }, [pending, started, searching]);
  useEffect(() => {
    if (!started || pending || next < 0 || sample) return;
    let live = true;
    const timer = window.setTimeout(async () => {
      try {
        const data = next === 0 ? opening : await read?.(tokens[next], () => live, true);
        if (live && data) setSample({ index: next, data });
        else if (live) record(next, null);
      } catch {
        if (live) record(next, null);
      }
    }, searching ? 0 : 32);
    return () => { live = false; window.clearTimeout(timer); };
  }, [started, next, opening, read, tokens, sample, pending, record, searching]);

  return {
    entries, sizes, offset, total, before, lists,
    progress: entries.filter(Boolean).length,
    busy: next >= 0,
    partial: entries.some(entry => entry === null || entry?.partial),
    failed: entries.includes(null),
    retry: () => setEntries(entries => entries.map(entry => entry ?? undefined)),
    probe: sample ? <Measure key={sample.index} sample={sample} offset={offsets[sample.index]}
      before={history[sample.index]} record={record} /> : null,
  };
}
