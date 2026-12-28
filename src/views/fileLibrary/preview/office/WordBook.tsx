import { createContext, useContext, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import type { OfficeLayout } from "../../../../types/fileWorkspace";
import type { Translator } from "../../../../types/ui";
import { ReaderTools } from "../PreviewReader";
import { WordPagePicker } from "./WordPagePicker";
import { WordSequence } from "./WordPages";
import { countWordMatches, markWordMatch } from "./wordSearch";
import { useWordIndex, type WordSource } from "./useWordIndex";

type Props = {
  host: RefObject<HTMLElement | null>;
  source: WordSource;
  plain: boolean;
  visual?: OfficeLayout;
  navigate: (part: number) => void;
  navigation: ReactNode;
  open: boolean;
  dismiss: () => void;
  canSearch: boolean;
  canZoom: boolean;
  zh: boolean;
  t: Translator;
  children: ReactNode;
};

function locate(sizes: number[], index: number) {
  for (let part = 0; part < sizes.length; part++) {
    if (index < sizes[part]) return { part, local: index };
    index -= sizes[part];
  }
}

export function WordBook({
  host, source, plain, visual, navigate, navigation, open, dismiss, canSearch, canZoom, zh, t, children
}: Props) {
  const { displayed, current, pending, tokens } = source;
  const input = useRef<HTMLInputElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const [zoom, setZoom] = useState(100);
  const [query, setQuery] = useState("");
  const [composing, setComposing] = useState(false);
  const [index, setIndex] = useState(0);
  const [seek, setSeek] = useState(0);
  const [destination, setDestination] = useState<ReturnType<typeof locate>>();
  const search = canSearch && open && !composing ? query : "";
  const book = useWordIndex(source, body, plain, !!search);
  const counts = useMemo(() => book.entries.map(entry =>
    entry && search ? countWordMatches(plain ? entry.plain : entry.visual, search) : 0
  ), [book.entries, plain, search]);
  const total = counts.reduce((n, x) => n + x, 0);
  const active = index < total ? index : 0;
  const hit = locate(counts, active);
  const target = hit?.part;
  const local = hit?.local;
  const progress = (label: string) => label.replace("{done}", String(book.progress)).replace("{total}", String(tokens.length));
  const status = !search ? "" : [
    total ? (active + 1) + " / " + total : !book.busy && !book.partial ? t("previewWordNoMatches") : "",
    book.busy ? progress(t("previewWordSearching")) : book.partial ? t("previewWordPartial") : "",
  ].filter(Boolean).join(" · ");

  useLayoutEffect(() => {
    if (open) { input.current?.focus(); input.current?.select(); }
    else { setQuery(""); setComposing(false); }
  }, [open]);
  useLayoutEffect(() => { setIndex(0); }, [search, plain]);
  // Don't move the user to an out-of-order match while earlier parts load.
  const ready = target !== undefined && !book.entries.slice(0, target).includes(undefined);
  useLayoutEffect(() => {
    if (ready && target !== undefined) {
      setDestination(undefined);
      navigate(target);
    }
  }, [ready, target, search, navigate, seek]);
  useLayoutEffect(() => {
    if (!ready || !current || target !== displayed || local === undefined || pending) return;
    let live = true;
    let unmark: (() => void) | undefined;
    queueMicrotask(() => {
      if (live && body.current) unmark = markWordMatch(body.current, search, local);
    });
    return () => { live = false; unmark?.(); };
  }, [current, displayed, ready, pending, target, local, search, zoom, plain, seek, book.before]);
  function move(step: number) {
    if (!total) return;
    setIndex((active + step + total) % total);
    // A single hit must still be reachable after manual navigation.
    setSeek(value => value + 1);
  }

  return <>
    <div className="zc-office-tools zc-word-navigation">
      {navigation}
      {book.busy && !search && <span className="zc-word-progress">{progress(t("previewWordPaginating"))}</span>}
      {book.failed && <button type="button" onClick={book.retry}>{t("previewWordRetryIndex")}</button>}
      {visual && (
        <WordPagePicker key={displayed} host={host} page={visual.pages[0]} t={t} inPart disabled={pending}
          book={{
            arrived: () => setDestination(undefined),
            match: ready && target === displayed ? JSON.stringify([search, local, seek]) : undefined,
            offset: book.offset, total: book.total,
            destination: destination?.part === displayed ? destination.local : undefined,
            jump: (page) => {
              const dest = locate(book.sizes, page);
              if (!dest) return;
              setDestination(dest);
              navigate(dest.part);
            },
          }}
        />
      )}
    </div>
    {(canSearch || canZoom) && <ReaderTools
      {...{ canSearch, canZoom, zh, t, input, query, setQuery, move, zoom, setZoom, status }}
      compact={{ open, dismiss }} navigable={total > 0} findLabel={t("previewWordFind")} composing={setComposing}
    />}
    {book.probe}
    <WordSequence.Provider value={{ offset: book.offset, total: book.total, before: book.before, lists: book.lists }}>
      <WordBodyContext.Provider value={{ ref: body, zoom }}>{children}</WordBodyContext.Provider>
    </WordSequence.Provider>
  </>;
}

const WordBodyContext = createContext<{ ref: RefObject<HTMLDivElement | null>; zoom: number } | null>(null);
export function WordBody({ children }: { children: ReactNode }) {
  const value = useContext(WordBodyContext);
  return <div ref={value?.ref} className="zc-preview-reader-body" style={{ zoom: (value?.zoom ?? 100) / 100 }}>{children}</div>;
}
