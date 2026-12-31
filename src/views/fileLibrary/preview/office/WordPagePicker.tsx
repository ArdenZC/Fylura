import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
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
}: {
  host: RefObject<HTMLElement | null>;
  t: Translator;
  page: OfficeNode;
}) {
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
      const index =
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
    return () => {
      resize?.disconnect();
      box.removeEventListener("scroll", schedule);
      if (frame) cancelAnimationFrame(frame);
    };
  }, [host, page]);
  function scroll(index: number) {
    const box = viewport(host);
    const pages = box?.getElementsByClassName("zc-word-page");
    const destination = pages?.[index];
    if (!box || !destination) return;
    box.scrollTop += destination.getBoundingClientRect().top - inset(box);
    selected.current = { top: box.scrollTop, height: box.scrollHeight, viewport: box.clientHeight };
    setPosition({ index, count: pages.length });
  }
  return position.count < 2 ? null :
    <WordPageControls t={t} selection={position.index} count={position.count} go={scroll} />;
}

// Offer the measured prefix immediately. A full total is truthful only
// after every flow (including any retried one) has a measured page count.
export function WordPageControls({ t, selection, count, go, continuous, complete = true }: {
  t: Translator;
  selection: number;
  count: number;
  go: (page: number) => void;
  continuous?: boolean;
  complete?: boolean;
}) {
  const label = (i: number) => t(complete ? "previewPdfPage" : "previewWordPageNumber")
    .replace("{page}", String(i + 1)).replace("{pages}", String(count));
  const title = label(selection);
  const options = useMemo(() => count > 1024 ? null : Array.from({ length: count }, (_, i) => (
    <option key={i} value={i}>{continuous ? label(i) : (i + 1) + " / " + count}</option>
  )), [t, count, continuous, complete]);
  const total = continuous && complete ? count : undefined;
  if (count < 2) return <span>{title}</span>;
  return (
    <div className="zc-office-pages">
      {continuous && <button type="button" disabled={selection === 0}
        aria-label={t("previewOfficePrevious")} title={t("previewOfficePrevious")} onClick={() => go(selection - 1)}>
        <ChevronLeft size={15} />
      </button>}
      {options ? (
        <select data-word-total={total} aria-label={title} title={title} value={selection}
          onChange={e => go(Number(e.currentTarget.value))}>
          {options}
        </select>
      ) : (
        <label>
          <input type="number" min={1} max={count} defaultValue={selection + 1}
            ref={input => { if (input && input !== document.activeElement) input.value = String(selection + 1); }}
            aria-label={title} data-word-total={total} onKeyDown={event => {
              if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
              event.preventDefault();
              const n = event.currentTarget.valueAsNumber;
              if (Number.isInteger(n) && n >= 1 && n <= count) go(n - 1);
            }} onBlur={event => { event.currentTarget.value = String(selection + 1); }} />
          {complete && " / " + count}
        </label>
      )}
      {continuous && <button type="button" disabled={selection >= count - 1}
        aria-label={t("previewOfficeNext")} title={t("previewOfficeNext")} onClick={() => go(selection + 1)}>
        <ChevronRight size={15} />
      </button>}
    </div>
  );
}
