import { createPortal } from "react-dom";
import { useContext, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, CodeXml, BookOpen } from "lucide-react";
import type { Translator } from "../../../types/ui";
import { ReaderActionSlot, TextPreviewReader } from "./PreviewReader";
import { useDocumentPictures, type AssetSource } from "./office/parts";
import { staticPage, PageImages } from "./staticPage";
import "./pageReader.css";

type Chapter = { title: string; html: string; images?: Record<string, unknown> };
function chapters(text: string): Chapter[] {
  try {
    const list: unknown = JSON.parse(text);
    if (
      Array.isArray(list) &&
      list.length <= 256 &&
      list.every((c) => c && typeof c.title === "string" && typeof c.html === "string")
    )
      return list;
  } catch {
    /* Invalid bundles are never interpreted as markup. */
  }
  return [];
}

export function PageReader({
  text,
  book,
  partial,
  zh,
  t,
  canSearch,
  canZoom,
  selectable,
  assets
}: {
  assets?: AssetSource;
  text: string;
  book: boolean;
  partial: boolean;
  zh: boolean;
  t: Translator;
  canSearch: boolean;
  canZoom: boolean;
  selectable: boolean;
}) {
  const slot = useContext(ReaderActionSlot);
  const [index, setIndex] = useState(0);
  const [code, setCode] = useState(false);
  const scroll = useRef<HTMLDivElement>(null);
  const items = useMemo<Chapter[]>(() => (book ? chapters(text) : [{ title: "", html: text }]), [book, text]);
  const current = items[index];
  const pictures = useMemo(
    () =>
      items.map((chapter) => {
        const found = new Map<string, [string, string]>();
        if (chapter.images && typeof chapter.images === "object") {
          for (const [key, ref] of Object.entries(chapter.images).slice(0, 32)) {
            if (
              Array.isArray(ref) &&
              typeof ref[0] === "string" &&
              /^preview-asset-[0-9a-f-]{36}$/.test(ref[0]) &&
              ["image/png", "image/jpeg"].includes(ref[1])
            )
              found.set(key, [ref[0], ref[1]]);
          }
        }
        return found;
      }),
    [items]
  );
  const tokens = useMemo(() => new Map(pictures.flatMap((set) => Array.from(set.values()))), [pictures]);
  const urls = useDocumentPictures(assets, tokens);
  const page = useMemo(
    () =>
      current && !code
        ? staticPage(current.html, new Map(Array.from(pictures[index], ([path, [token]]) => [path, token])), zh)
        : null,
    [current, code, pictures, index, zh]
  );
  const deckWidth = page?.deckWidth;
  useLayoutEffect(() => {
    const viewport = scroll.current;
    if (!deckWidth || !viewport) return;
    // Fit the authored canvas once at 100%. Reader zoom must still enlarge it.
    const fit = () => {
      const style = getComputedStyle(viewport);
      const available = viewport.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
      if (!(available > 0)) return;
      const width = Math.min(deckWidth, 1080, available);
      viewport.style.setProperty("--zc-html-slide-fit", String(width / deckWidth));
      viewport.style.setProperty("--zc-html-deck-width", width + "px");
    };
    fit();
    let frame = 0;
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(fit);
    }) : null;
    observer?.observe(viewport);
    return () => {
      observer?.disconnect();
      if (frame) cancelAnimationFrame(frame);
      viewport.style.removeProperty("--zc-html-slide-fit");
      viewport.style.removeProperty("--zc-html-deck-width");
    };
  }, [deckWidth]);
  if (!current) return <p role="status">{t("previewContentFailed")}</p>;
  const move = (to: number) => {
    setIndex(to);
    scroll.current?.scrollTo(0, 0);
  };
  const label = code ? (zh ? "查看网页" : "Preview page") : zh ? "查看源码" : "View source";
  const switchView = (
    <button
      type="button"
      aria-label={label}
      title={label}
      className={slot ? "zc-quick-preview-action" : undefined}
      onClick={() => {
        setCode(!code);
        scroll.current?.scrollTo(0, 0);
      }}
    >
      {code ? <BookOpen size={15} aria-hidden="true" /> : <CodeXml size={15} aria-hidden="true" />}
      {!slot && label}
    </button>
  );
  return (
    <article
      className="zc-page-reader"
      data-preview-representation="text"
      data-preview-selectable={selectable}
      data-page-kind={book ? "epub" : "html"}
    >
      {!book && slot && createPortal(switchView, slot)}
      {(book || !slot || partial || page?.partial) && (
        <div className="zc-page-bar">
          {book ? (
            <>
              <button
                type="button"
                disabled={index === 0}
                aria-label={zh ? "上一章" : "Previous chapter"}
                onClick={() => move(index - 1)}
              >
                <ChevronLeft size={16} />
              </button>
              <select
                aria-label={zh ? "选择章节" : "Choose chapter"}
                value={index}
                onChange={(event) => move(Number(event.target.value))}
              >
                {items.map((item, i) => (
                  <option key={i} value={i}>
                    {i + 1} / {items.length} · {item.title || (zh ? "章节" : "Chapter")}
                  </option>
                ))}
              </select>
              <button
                type="button"
                disabled={index === items.length - 1}
                aria-label={zh ? "下一章" : "Next chapter"}
                onClick={() => move(index + 1)}
              >
                <ChevronRight size={16} />
              </button>
            </>
          ) : (
            !slot && switchView
          )}
          {(partial || page?.partial) && <span role="status">{t(book ? "previewBookPartial" : "previewPartialContent")}</span>}
        </div>
      )}
      <PageImages.Provider value={urls}>
        <div className="zc-page-scroll" ref={scroll}>
          <TextPreviewReader key={index + ":" + code} {...{ zh, t, canSearch, canZoom }}>
            {code ? (
              <pre className="zc-preview-text-value">{current.html}</pre>
            ) : (
              <div className="zc-page-paper" data-static-deck={page?.slideCount || undefined}>
                {page?.content}
              </div>
            )}
          </TextPreviewReader>
        </div>
      </PageImages.Provider>
    </article>
  );
}
