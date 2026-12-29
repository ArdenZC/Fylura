import { memo, useLayoutEffect, useMemo, useRef, useState, type ComponentType } from "react";
import type { OfficePartResult } from "../../../../api/previewOfficeWire";
import type { Translator } from "../../../../types/ui";
import { ReaderTools } from "../PreviewReader";
import { WordPageControls } from "./WordPagePicker";
import { OfficeAssets, type AssetSource } from "./parts";
import { GraphicText } from "./graphicText";
import { countWordMatches, markWordMatch } from "./wordSearch";
import { useWordIndex, WordFlow, type WordSource } from "./useWordIndex";
import { useWordViewport } from "./useWordViewport";

type Props = {
  source: WordSource;
  assets?: AssetSource;
  onVisible: (data: OfficePartResult) => void;
  textView: ComponentType<{ lines: string[]; format: "docx"; t: Translator }>;
  plain: boolean;
  open: boolean;
  dismiss: () => void;
  canSearch: boolean;
  canZoom: boolean;
  zh: boolean;
  t: Translator;
};

function locate(sizes: number[], index: number) {
  for (let part = 0; part < sizes.length; part++) {
    if (index < sizes[part]) return { part, local: index };
    index -= sizes[part];
  }
}
type Destination = { part: number; local: number; query?: string; end?: boolean };

const Flow = memo(function Flow({ index, data, plain, t, textView: Text, ...sequence }: Pick<Props, "plain" | "t" | "textView"> &
  Omit<Parameters<typeof WordFlow>[0], "fallback" | "probe">) {
  const fallback = <Text lines={data.text.split("\n").filter(Boolean)} format="docx" t={t} />;
  return plain ? fallback : <WordFlow index={index} data={data} {...sequence} fallback={fallback} />;
});

export function WordBook({
  source, assets, onVisible, textView, plain, open, dismiss, canSearch, canZoom, zh, t
}: Props) {
  const { tokens, opening } = source;
  const input = useRef<HTMLInputElement>(null);
  const [zoom, setZoom] = useState(100);
  const [query, setQuery] = useState("");
  const [composing, setComposing] = useState(false);
  const [index, setIndex] = useState(0);
  const [seek, setSeek] = useState(0);
  const [destination, setDestination] = useState<Destination>();
  const search = canSearch && open && !composing ? query : "";
  const { box, body, wanted, view, select, reserve } = useWordViewport(tokens.length, zoom, plain, destination?.part);
  const book = useWordIndex(source, wanted, !!search);
  const visible = book.part(view.part);
  useLayoutEffect(() => { if (visible) onVisible(visible); }, [visible, onVisible]);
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
  // Don't move the user to an out-of-order match while earlier flows load.
  const ready = target !== undefined && !book.entries.slice(0, target).includes(undefined);
  useLayoutEffect(() => {
    if (ready && target !== undefined && local !== undefined) setDestination({ part: target, local, query: search });
    else setDestination(old => old?.query ? undefined : old);
  }, [ready, target, local, search, seek, plain]);

  const data = destination && book.part(destination.part);
  const before = destination && book.history[destination.part];
  useLayoutEffect(() => {
    if (!destination || data === undefined) return;
    let live = true;
    let unmark: (() => void) | undefined;
    // WordPages may split paragraphs and tables in its own layout effect.
    queueMicrotask(() => {
      const slot = body.current?.children[destination.part] as HTMLElement | undefined;
      if (!live || !slot) return;
      const pages = slot.getElementsByClassName("zc-word-page");
      if (data && destination.query) {
        unmark = markWordMatch(slot, destination.query, destination.local);
        const paper = slot.querySelector("mark")?.closest(".zc-word-page");
        select({ part: destination.part, local: paper ? Array.from(pages).indexOf(paper) : 0 });
      } else if (destination.end && box.current) {
        box.current.scrollTop = box.current.scrollHeight;
        select({ part: destination.part, local: Math.max(0, pages.length - 1) });
        setDestination(undefined);
      } else {
        select(destination, pages[destination.local] ?? slot);
        if (!destination.query) setDestination(undefined);
      }
    });
    return () => { live = false; unmark?.(); };
  }, [data, destination, before, plain, zoom]);
  function move(step: number) {
    if (!total) return;
    setIndex((active + step + total) % total);
    setSeek(value => value + 1);
  }
  const pages = book.offsets[book.offsets.length - 1];
  const numbered = !plain && !!book.sizes[view.part];
  const showProgress = book.busy && !search;

  return <>
    {(numbered || showProgress || book.failed) && <div className="zc-office-tools zc-word-navigation">
      {numbered && <WordPageControls t={t} continuous complete={!!book.total}
        count={pages} selection={book.offsets[view.part] + view.local}
        go={page => setDestination(locate(book.sizes, page))} />}
      {showProgress && <span className="zc-word-progress">{progress(t("previewWordPaginating"))}</span>}
      {book.failed && <button type="button" onClick={() => book.retry()}>{t("previewWordRetryIndex")}</button>}
    </div>}
    {(canSearch || canZoom) && <ReaderTools
      {...{ canSearch, canZoom, zh, t, input, query, setQuery, move, zoom, setZoom, status }}
      compact={{ open, dismiss }} navigable={total > 0} findLabel={t("previewWordFind")} composing={setComposing}
    />}
    {book.probe}
    <OfficeAssets value={assets} layout={opening.office}>
      <GraphicText.Provider value={t}>
        <div ref={box} className="zc-office-page zc-word-scroll" tabIndex={0}
          data-word-loading={book.pending !== undefined || undefined} onKeyDown={event => {
            if (event.target !== event.currentTarget || event.defaultPrevented || event.nativeEvent.isComposing ||
                event.keyCode === 229 || event.shiftKey || event.altKey) return;
            // Native smooth Home/End can stop early as offscreen heights change.
            const end = event.key === "End" || (event.metaKey && event.key === "ArrowDown");
            if (!end && event.key !== "Home" && !(event.metaKey && event.key === "ArrowUp")) return;
            event.preventDefault();
            setDestination({ part: end ? tokens.length - 1 : 0, local: 0, end });
          }}>
          <div ref={body} className="zc-preview-reader-body" style={{ zoom: zoom / 100 }}>
            {tokens.map((token, i) => {
              const mounted = wanted.includes(i);
              const part = mounted ? book.part(i) : undefined;
              return (
                <div key={token} data-word-slot={i} data-word-part-index={part ? i : undefined}
                  aria-hidden={!mounted || undefined}
                  style={part === undefined ? { height: reserve(i, book.entries[i]?.pages) } : undefined}>
                  {!mounted ? null : part ? (
                    <Flow index={i} data={part} {...{ plain, t, textView }} offset={book.offsets[i]}
                      total={book.total} before={book.history[i]} record={book.entries[i] ? undefined : book.record} />
                  ) : part === null ? (
                    <div className="zc-slide-state" role="status">
                      {t("previewWordPartUnavailable")}
                      <button type="button" onClick={() => {
                        box.current?.focus({ preventScroll: true });
                        book.retry(i);
                      }}>{t("previewWordPartRetry")}</button>
                    </div>
                  ) : <span className="zc-word-wait" role="status">{t("previewLoading")}</span>}
                </div>
              );
            })}
          </div>
        </div>
      </GraphicText.Provider>
    </OfficeAssets>
  </>;
}
