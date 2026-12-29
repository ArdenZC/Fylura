import { ChevronDown, ChevronUp, Minus, Plus, Search, ZoomIn } from "lucide-react";
import { createPortal } from "react-dom";
import { createContext, useContext, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { Translator } from "../../../types/ui";

const labels = {
  zh: { find: "在预览中查找", previous: "上一个匹配项", next: "下一个匹配项", reset: "重置缩放", empty: "没有匹配项" },
  en: { find: "Find in preview", previous: "Previous match", next: "Next match", reset: "Reset zoom", empty: "No matches" }
};

interface MatchGroup {
  node: Text;
  offsets: number[];
  start: number;
}

// Index rendered text nodes only. Never parse a query as markup or search attributes.
function findMatches(root: HTMLElement, query: string) {
  const groups: MatchGroup[] = [];
  let count = 0;
  if (query) {
    const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode() as Text | null; node; node = walker.nextNode() as Text | null) {
      // SVG metadata powers screen readers and tooltips, not visible matches.
      if (node.parentElement?.closest("svg title, svg desc, svg defs")) continue;
      const offsets: number[] = [];
      let match;
      while ((match = pattern.exec(node.data)) !== null) offsets.push(match.index);
      if (offsets.length) groups.push({ node, offsets, start: count });
      count += offsets.length;
    }
  }
  return { groups, count, query };
}

// The plain-text reader shares the host header with navigation. Its tools
// belong to the current request so they close automatically on a file change.
export const ReaderActionSlot = createContext<HTMLElement | null>(null);
// Undefined is a standalone reader. A null host is mounting its header.
export const OfficeToolsSlot = createContext<HTMLElement | null | undefined>(undefined);

export function TextPreviewReader(props: Omit<React.ComponentProps<typeof PreviewReader>, "compact">) {
  const slot = useContext(ReaderActionSlot);
  const [open, setOpen] = useState(false);
  const toggle = useRef<HTMLButtonElement>(null);
  const dismiss = () => {
    setOpen(false);
    toggle.current?.focus({ preventScroll: true });
  };
  const Icon = props.canSearch ? Search : ZoomIn;
  const label = props.canSearch ? labels[props.zh ? "zh" : "en"].find : props.t("previewPdfZoomIn");
  const button = <button type="button" className="zc-quick-preview-action" ref={toggle}
    data-preview-reader-toggle="true" data-reader-find={props.canSearch || undefined}
    aria-keyshortcuts={props.canSearch ? "Control+f Meta+f" : undefined}
    aria-label={label} title={label} aria-expanded={open} onClick={() => setOpen(value => !value)}>
    <Icon size={15} aria-hidden="true" />
  </button>;
  return <>
    {slot ? createPortal(button, slot) : button}
    <PreviewReader {...props} compact={{ open, dismiss }} />
  </>;
}

export function PreviewReader({ children, canSearch, canZoom, zh, t, compact }: {
  compact?: { open: boolean; dismiss: () => void };
  children: ReactNode;
  canSearch: boolean;
  canZoom: boolean;
  zh: boolean;
  t: Translator;
}) {
  const copy = labels[zh ? "zh" : "en"];
  // The parent keys each immutable preview request and version. Keep its DOM
  // stable across host updates so they cannot interrupt an active match.
  const [content] = useState(children);
  const body = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [zoom, setZoom] = useState(100);
  const [matches, setMatches] = useState<ReturnType<typeof findMatches>>({ groups: [], count: 0, query: "" });

  useLayoutEffect(() => {
    if (!canSearch || !body.current) return;
    setMatches(findMatches(body.current, query));
    setIndex(0);
  }, [query, canSearch]);

  useLayoutEffect(() => {
    const group = matches.groups.find(({ start, offsets }) => index >= start && index < start + offsets.length);
    if (matches.query !== query || !canSearch || !group || !body.current?.contains(group.node)) return;
    const { node, offsets, start } = group;
    const offset = offsets[index - start];
    // Only one mark, even for a prefix with thousands of identical characters.
    const svg = node.parentElement?.namespaceURI === "http://www.w3.org/2000/svg";
    const mark = svg ? document.createElementNS("http://www.w3.org/2000/svg", "tspan") : document.createElement("mark");
    if (svg) {
      mark.setAttribute("fill", "#141e2a");
      mark.setAttribute("stroke", "#ffde86");
      mark.setAttribute("stroke-width", "4");
      mark.setAttribute("paint-order", "stroke");
      mark.setAttribute("data-preview-match", "true");
    }
    const tail = node.splitText(offset + query.length);
    const hit = node.splitText(offset);
    hit.replaceWith(mark);
    mark.append(hit);
    const reveal = () => {
      // A short match near the leading edge can snap to the previous diagram.
      const step = mark.closest<HTMLElement>(".zc-step");
      const track = step?.parentElement;
      if (step && track) {
        const i = Array.prototype.indexOf.call(track.children, step);
        track.scrollLeft = track.scrollWidth * i / track.children.length;
      }
      mark.scrollIntoView?.({ block: "center", inline: "nearest" });
    };
    const sheet = mark.closest(".zc-layout-sheet");
    // WebKit restores the old scroll offsets during zoom. Reveal the match
    // after the sheet has its new viewport and sticky row/column offsets.
    const resize = sheet && typeof ResizeObserver !== "undefined" ? new ResizeObserver(reveal) : null;
    if (sheet && resize) resize.observe(sheet);
    else reveal();
    return () => {
      resize?.disconnect();
      node.appendData(hit.data + tail.data);
      mark.remove();
      tail.remove();
    };
  }, [canSearch, matches, index, query, zoom]);

  const open = compact?.open;
  const previouslyOpen = useRef(open);
  useLayoutEffect(() => {
    // Remounting the page while Find is already open must leave a focused
    // page picker in control of its arrow keys.
    if (open && !previouslyOpen.current) {
      input.current?.focus({ preventScroll: true });
      input.current?.select();
    } else if (open === false) setQuery("");
    previouslyOpen.current = open;
  }, [open]);

  const move = (step: number) => {
    if (matches.count) setIndex((current) => (current + step + matches.count) % matches.count);
  };

  return <>
    <ReaderTools {...{ compact, canSearch, canZoom, input, query, setQuery, move, zoom, setZoom, zh, t }}
      navigable={!!matches.count}
      status={query && (matches.count ? `${index + 1} / ${matches.count}` : copy.empty)} />
    <div ref={body} className="zc-preview-reader-body" style={{ zoom: canZoom ? zoom / 100 : 1 }}>{content}</div>
  </>;
}

export function ReaderTools({
  compact, canSearch, canZoom, input, query, setQuery, move, zoom, setZoom, zh, t, navigable, status, findLabel, composing
}: {
  compact?: { open: boolean; dismiss: () => void };
  canSearch: boolean;
  canZoom: boolean;
  input: React.RefObject<HTMLInputElement | null>;
  query: string;
  setQuery: (value: string) => void;
  move: (step: number) => void;
  zoom: number;
  setZoom: (value: number) => void;
  zh: boolean;
  t: Translator;
  navigable: boolean;
  status: ReactNode;
  findLabel?: string;
  composing?: (active: boolean) => void;
}) {
  const copy = labels[zh ? "zh" : "en"];
  // Keep keyboard focus inside the toolbar even at a zoom limit. Disabling
  // the focused button natively would send the next Escape to the window.
  function zoomTo(button: HTMLButtonElement, value: number) {
    button.focus({ preventScroll: true });
    if (value >= 70 && value <= 200) setZoom(value);
  }
  return (
    <div className="zc-preview-reader-tools" hidden={compact?.open === false} onKeyDown={event=>{
      if (compact && event.key==="Escape" && !event.nativeEvent.isComposing) {
        event.preventDefault(); event.stopPropagation(); compact.dismiss();
      }
    }}>
      {canSearch && <>
        <input ref={input} type="search" placeholder={findLabel ?? copy.find} aria-label={findLabel ?? copy.find} maxLength={256}
          aria-keyshortcuts="Control+f Meta+f" value={query}
          onChange={(event) => setQuery(event.currentTarget.value)}
          onCompositionStart={() => composing?.(true)} onCompositionEnd={() => composing?.(false)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.key !== "Enter") return;
            event.preventDefault();
            event.stopPropagation();
            move(event.shiftKey ? -1 : 1);
          }} />
        <span role="status">{status}</span>
        <button type="button" disabled={!navigable} aria-label={copy.previous} title={copy.previous + " (Shift+Enter)"} onClick={() => move(-1)}><ChevronUp size={15} /></button>
        <button type="button" disabled={!navigable} aria-label={copy.next} title={copy.next + " (Enter)"} onClick={() => move(1)}><ChevronDown size={15} /></button>
      </>}
      {canZoom && <div>
        <button type="button" aria-disabled={zoom <= 70} aria-label={t("previewPdfZoomOut")} onClick={e => zoomTo(e.currentTarget, zoom - 10)}><Minus size={14} /></button>
        <button type="button" title={copy.reset} aria-label={copy.reset + " " + zoom + "%"} onClick={e => zoomTo(e.currentTarget, 100)}>{zoom}%</button>
        <button type="button" aria-disabled={zoom >= 200} aria-label={t("previewPdfZoomIn")} onClick={e => zoomTo(e.currentTarget, zoom + 10)}><Plus size={14} /></button>
      </div>}
      {compact && <button type="button" onClick={compact.dismiss} aria-label={zh ? "收起工具" : "Hide tools"}>×</button>}
    </div>
  );
}
