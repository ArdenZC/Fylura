import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import type { OfficeNode } from "../../../../types/fileWorkspace";
import type { Translator } from "../../../../types/ui";

function viewport(host: RefObject<HTMLElement | null>) {
  return host.current?.querySelector<HTMLElement>(".zc-office-page");
}
function inset(box: HTMLElement) {
  const tools = box.querySelector<HTMLElement>(".zc-preview-reader-tools:not([hidden])");
  return box.getBoundingClientRect().top + (tools?.offsetHeight ?? 0) + 6;
}

// The number belongs to the measured preview, independent of file navigation.
export function WordPagePicker({
  host,
  t,
  page,
  inPart = false,
  disabled = false,
  book,
}: {
  host: RefObject<HTMLElement | null>;
  t: Translator;
  page: OfficeNode;
  inPart?: boolean;
  disabled?: boolean;
  book?: {
    offset?: number;
    total?: number;
    destination?: number;
    arrived: () => void;
    match?: string;
    jump: (page: number) => void;
  };
}) {
  const match = book?.match;
  const [position, setPosition] = useState({ index: 0, count: 0 });
  // Several pages can share a scroll position when the viewport is tall.
  // Retain the chosen page until the next scroll or layout change.
  const selected = useRef<{ top: number; height: number; viewport: number } | null>(null);
  useEffect(() => {
    selected.current = null;
    const box = viewport(host);
    const document = box?.querySelector(".zc-word-pages");
    if (!box || !document) {
      setPosition({ index: 0, count: 0 });
      return;
    }
    let frame = 0;
    const pages = document.getElementsByClassName("zc-word-page");
    const update = () => {
      frame = 0;
      const chosen = selected.current;
      if (
        chosen &&
        chosen.top === box.scrollTop &&
        chosen.height === box.scrollHeight &&
        chosen.viewport === box.clientHeight
      )
        return;
      selected.current = null;
      const anchor = inset(box) + Math.min(100, box.clientHeight * 0.25);
      let low = 0,
        high = pages.length;
      while (low < high) {
        const mid = (low + high) >> 1;
        if (pages[mid].getBoundingClientRect().top <= anchor) low = mid + 1;
        else high = mid;
      }
      // A centered match can sit on the second of two visible pages.
      // The page field should follow that match until it scrolls out of view.
      const mark = match ? document.querySelector("mark") : null;
      const rect = mark?.getBoundingClientRect();
      const visible = rect && rect.bottom > inset(box) && rect.top < box.getBoundingClientRect().bottom;
      const paper = visible && mark?.closest(".zc-word-page");
      const hit = paper ? Array.from(pages).indexOf(paper) : -1;
      const index = hit >= 0 ? hit :
        box.scrollTop <= 0
          ? 0
          : box.scrollHeight > box.clientHeight && box.scrollTop + box.clientHeight >= box.scrollHeight - 1
            ? Math.max(0, pages.length - 1)
            : Math.max(0, low - 1);
      setPosition((old) =>
        old.index === index && old.count === pages.length ? old : { index, count: pages.length }
      );
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    const resize = typeof ResizeObserver !== "undefined" ? new ResizeObserver(schedule) : null;
    resize?.observe(box);
    resize?.observe(document);
    box.addEventListener("scroll", schedule, { passive: true });
    update();
    if (match && typeof requestAnimationFrame !== "undefined") schedule();
    return () => {
      resize?.disconnect();
      box.removeEventListener("scroll", schedule);
      if (frame) cancelAnimationFrame(frame);
    };
  }, [host, page, match]);
  function scroll(index: number) {
    const box = viewport(host);
    const pages = box?.getElementsByClassName("zc-word-page");
    const destination = pages?.[index];
    if (!box || !destination) return;
    box.scrollTop += destination.getBoundingClientRect().top - inset(box);
    selected.current = { top: box.scrollTop, height: box.scrollHeight, viewport: box.clientHeight };
    setPosition({ index, count: pages.length });
  }
  const requested = book?.destination;
  useLayoutEffect(() => {
    if (requested === undefined || disabled) return;
    let live = true;
    queueMicrotask(() => {
      if (!live) return;
      scroll(requested);
      book?.arrived();
    });
    return () => { live = false; };
  }, [page, requested, disabled, position.count]);

  const { index, count } = position;
  if (!count || (!inPart && count < 2)) return null;
  const whole = !!book?.total && book.offset !== undefined;
  const total = whole ? book!.total! : count;
  const offset = book?.offset ?? 0;
  const selection = whole ? offset + index : index;
  const pageLabel = (i: number) => {
    if (inPart && !whole && offset) return t("previewWordPageNumber").replace("{page}", String(offset + i + 1));
    return t(inPart && !whole ? "previewWordPartPage" : "previewPdfPage")
      .replace("{page}", String(i + 1))
      .replace("{pages}", String(total));
  };
  const label = pageLabel(selection);
  const go = (i: number) => {
    if (whole && (i < offset || i >= offset + count)) book!.jump(i);
    else scroll(whole ? i - offset : i);
  };
  if (total === 1) return <span data-word-part-page>{label}</span>;
  // A very long document should not create tens of thousands of option elements.
  if (total > 1024) return (
    <label className="zc-office-pages">
      <input type="number" min={1} max={total} key={selection} defaultValue={selection + 1}
        aria-label={label} data-word-part-page data-word-total={total} onKeyDown={(event) => {
          if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
          event.preventDefault();
          const n = event.currentTarget.valueAsNumber;
          if (Number.isInteger(n) && n >= 1 && n <= total) go(n - 1);
        }} disabled={disabled} />
      / {total}
    </label>
  );
  return (
    <div className="zc-office-pages">
      {whole && <button type="button" disabled={disabled || selection === 0}
        aria-label={t("previewOfficePrevious")} title={t("previewOfficePrevious")} onClick={() => go(selection - 1)}>
        <ChevronLeft size={15} />
      </button>}
      <select
        data-word-part-page={inPart || undefined}
        data-word-total={whole ? total : undefined}
        disabled={disabled}
        aria-label={label}
        title={label}
        value={selection}
        onChange={(e) => go(Number(e.currentTarget.value))}
      >
        {Array.from({ length: total }, (_, i) => (
          <option key={i} value={i}>
            {inPart ? pageLabel(i) : (i + 1) + " / " + total}
          </option>
        ))}
      </select>
      {whole && <button type="button" disabled={disabled || selection >= total - 1}
        aria-label={t("previewOfficeNext")} title={t("previewOfficeNext")} onClick={() => go(selection + 1)}>
        <ChevronRight size={15} />
      </button>}
    </div>
  );
}
