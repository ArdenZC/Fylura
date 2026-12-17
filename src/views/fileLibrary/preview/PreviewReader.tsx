import { ChevronDown, ChevronUp, Minus, Plus } from "lucide-react";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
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
      const offsets: number[] = [];
      let match;
      while ((match = pattern.exec(node.data)) !== null) offsets.push(match.index);
      if (offsets.length) groups.push({ node, offsets, start: count });
      count += offsets.length;
    }
  }
  return { groups, count, query };
}

export function PreviewReader({ children, canSearch, canZoom, zh, t }: {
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
    const mark = document.createElement("mark");
    const tail = node.splitText(offset + query.length);
    const hit = node.splitText(offset);
    hit.replaceWith(mark);
    mark.append(hit);
    mark.scrollIntoView?.({ block: "center", inline: "nearest" });
    return () => {
      node.appendData(hit.data + tail.data);
      mark.remove();
      tail.remove();
    };
  }, [canSearch, matches, index, query, zoom]);

  const move = (step: number) => {
    if (matches.count) setIndex((current) => (current + step + matches.count) % matches.count);
  };

  return <>
    <div className="zc-preview-reader-tools">
      {canSearch && <>
        <input type="search" placeholder={copy.find} aria-label={copy.find} maxLength={256}
          aria-keyshortcuts="Control+f Meta+f" value={query}
          onChange={(event) => setQuery(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.key !== "Enter") return;
            event.preventDefault();
            event.stopPropagation();
            move(event.shiftKey ? -1 : 1);
          }} />
        <span role="status">{query && (matches.count ? `${index + 1} / ${matches.count}` : copy.empty)}</span>
        <button type="button" disabled={!matches.count} aria-label={copy.previous} title={copy.previous + " (Shift+Enter)"} onClick={() => move(-1)}><ChevronUp size={15} /></button>
        <button type="button" disabled={!matches.count} aria-label={copy.next} title={copy.next + " (Enter)"} onClick={() => move(1)}><ChevronDown size={15} /></button>
      </>}
      {canZoom && <div>
        <button type="button" disabled={zoom <= 70} aria-label={t("previewPdfZoomOut")} onClick={() => setZoom(zoom - 10)}><Minus size={14} /></button>
        <button type="button" title={copy.reset} aria-label={copy.reset + " " + zoom + "%"} onClick={() => setZoom(100)}>{zoom}%</button>
        <button type="button" disabled={zoom >= 200} aria-label={t("previewPdfZoomIn")} onClick={() => setZoom(zoom + 10)}><Plus size={14} /></button>
      </div>}
    </div>
    <div ref={body} className="zc-preview-reader-body" style={{ zoom: canZoom ? zoom / 100 : 1 }}>{content}</div>
  </>;
}
