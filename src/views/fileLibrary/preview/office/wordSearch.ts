// A Word run may change style in the middle of a word. Hard breaks,
// table cells and generated page fields are boundaries.
type Piece = { node: Text; start: number };
export function wordText(root: HTMLElement, pieces?: Piece[]) {
  let text = "";
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, {
    acceptNode(node) {
      if (node instanceof Element && node.matches(".zc-word-picture, .zc-word-marker, svg, [aria-hidden=true]"))
        return NodeFilter.FILTER_REJECT;
      return NodeFilter.FILTER_ACCEPT;
    },
  });
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node instanceof Text) {
      if (node.parentElement?.hasAttribute("data-word-field")) continue;
      pieces?.push({ node, start: text.length });
      text += node.data;
    } else if ((node as Element).matches("p,h2,h3,br,td,[data-word-field]")) {
      text += "\n";
    }
  }
  return text;
}

function pattern(query: string) {
  return new RegExp(query.replace(/[.*+?^{}$()|[\]\\]/g, "\\$&"), "giu");
}

export function countWordMatches(text: string, query: string) {
  if (!query) return 0;
  const re = pattern(query);
  let count = 0;
  while (re.test(text)) count++;
  return count;
}

// Keep a single active selection. Do not retain ranges or nodes of other parts.
export function markWordMatch(root: HTMLElement, query: string, ordinal: number) {
  if (!query || ordinal < 0) return;
  const pieces: Piece[] = [];
  const text = wordText(root, pieces);
  const re = pattern(query);
  for (let i = 0; i <= ordinal; i++) if (!re.test(text)) return;
  const start = re.lastIndex - query.length;
  const restore: (() => void)[] = [];
  for (const { node, start: at } of pieces) {
    if (at >= re.lastIndex) break;
    if (at + node.length <= start || !node.length) continue;
    const tail = node.splitText(Math.min(node.length, re.lastIndex - at));
    const hit = node.splitText(Math.max(start - at, 0));
    const mark = document.createElement("mark");
    hit.replaceWith(mark);
    mark.append(hit);
    if (!restore.length) mark.scrollIntoView?.({ block: "center", inline: "nearest" });
    restore.push(() => {
      node.appendData(hit.data + tail.data);
      mark.remove();
      tail.remove();
    });
  }
  return () => restore.forEach((reset) => reset());
}
