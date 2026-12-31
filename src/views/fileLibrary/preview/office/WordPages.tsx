import { createContext, useContext, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { all, child, num, Paper } from "./parts";
import { twip, val, type ListChanges } from "./wordFlow";
import { WordFrame } from "./WordPicture";
import { paginateWordBlocks } from "./wordPagination";

export const WordSequence = createContext<{
  offset?: number;
  total?: number;
  before?: ListChanges;
  lists: RefObject<ListChanges | undefined>;
} | null>(null);
const Page = createContext<{ pageNumber?: number; pageCount?: number }>({});
export function PageValue({ kind }: { kind: "pageNumber" | "pageCount" }) {
  return <span data-word-field={kind}>{useContext(Page)[kind] ?? "…"}</span>;
}

// Word can put a saved pagination hint or an explicit page break midway
// through a run. Keep both the run and paragraph styles on each side.
function isPageBreak(item: N) {
  return item.k === "lastRenderedPageBreak" || (item.k === "br" && item.a?.type === "page");
}

function splitPages(blocks: N[]) {
  const pages: N[][] = [[]];
  const next = () => {
    if (pages.at(-1)!.length) pages.push([]);
  };
  for (const block of blocks) {
    if (block.k === "tbl") {
      pages.at(-1)!.push(block);
      continue;
    }
    if (block.k !== "p") continue;
    const props = child(block, "pPr");
    if (child(props, "pageBreakBefore") && !["0", "false", "off"].includes(val(props, "pageBreakBefore") ?? ""))
      next();
    // Most paragraphs have no page break. Keep their original runs instead
    // of allocating a second set of nodes that will be thrown away.
    if (!block.c?.some((run) => run.k === "r" && run.c?.some(isPageBreak))) {
      pages.at(-1)!.push(block);
      continue;
    }
    let runs: N[] = [],
      split = false;
    let continued = false;
    const flush = () => {
      if (!runs.length) return;
      // A paragraph continued on the next page is still the same list item.
      const current = continued
        ? {
            k: "pPr",
            c: [
              ...(props?.c ?? []).filter((n) => n.k !== "numPr"),
              { k: "numPr", c: [{ k: "numId", a: { val: "0" } }] },
            ],
          }
        : props;
      pages.at(-1)!.push({ ...block, c: current ? [current, ...runs] : runs });
      continued = true;
      runs = [];
    };
    for (const run of block.c ?? []) {
      if (run.k !== "r") continue;
      const style = child(run, "rPr");
      let items: N[] = [];
      const commit = () => {
        if (items.length) runs.push({ ...run, c: style ? [style, ...items] : items });
        items = [];
      };
      for (const item of run.c ?? []) {
        if (isPageBreak(item)) {
          commit();
          flush();
          next();
          split = true;
        } else if (item.k !== "rPr") items.push(item);
      }
      commit();
    }
    if (split) flush();
    else pages.at(-1)!.push(block);
  }
  return pages.filter((pg) => pg.length);
}

type Block = (n: N, i: number) => ReactNode;

// A section's properties occur at its end. Missing references inherit the
// previous section's member for that variant, including a blank first page.
export function buildWordDocument(page: N, render: Block, renderMargin: Block) {
  const stories = new Map<string, { blocks: ReactNode[]; nodes: number; images: number }>();
  function size(n: N): number {
    return 1 + (n.c ?? []).reduce((s, v) => s + size(v), 0);
  }
  const even = !!child(page, "evenAndOddHeaders");
  const blocks = page.c ?? [];
  const refs = new Map<string, string>();
  type Group = { section?: N; refs: Map<string, string>; start: boolean; blocks: ReactNode[] };
  const groups: Group[] = [];
  let body: N[] = [];
  const flush = (section?: N) => {
    for (const ref of section?.c ?? []) {
      if ((ref.k === "headerReference" || ref.k === "footerReference") && ref.a?.id) {
        const variant = ref.a.type ?? "default";
        if (["first", "even", "default"].includes(variant)) refs.set(ref.k + variant, ref.a.id);
      }
    }
    splitPages(body).forEach((pg, i) =>
      groups.push({ section, refs: new Map(refs), start: i === 0, blocks: pg.map(render) })
    );
    body = [];
  };
  for (const n of blocks) {
    if (n.k === "p" || n.k === "tbl") body.push(n);
    const section = n.k === "sectPr" ? n : child(child(n, "pPr"), "sectPr");
    if (section) flush(section);
  }
  if (body.length) flush();
  for (const n of blocks) {
    if ((n.k === "header" || n.k === "footer") && n.a?.id) {
      stories.set(n.k + n.a.id, { blocks: (n.c ?? []).map(renderMargin), nodes: size(n), images: all(n, "blip").length });
    }
  }
  return { groups, stories, even };
}

// Measure complete body blocks at their document width before first paint.
// Headers and footers stay in flow so a large logo cannot cover the body.
type WordLayout = ReturnType<typeof buildWordDocument>;
export function WordPages({ document, fallback }: { document: WordLayout; fallback: ReactNode }) {
  const host = useRef<HTMLDivElement>(null);
  const sequence = useContext(WordSequence);
  const { groups, stories, even } = document;
  const parity = even ? (sequence?.offset ?? 0) % 2 : 0;
  const [measured, setMeasured] = useState<{ source: WordLayout; parity: number; parts: ReactNode[][][] }>();
  const slices = measured?.source === document && measured.parity === parity ? measured.parts : undefined;
  useLayoutEffect(() => {
    if (slices || !host.current) return;
    const pages = host.current.querySelectorAll<HTMLElement>(".zc-word-page");
    if (pages.length !== groups.length) return;
    const result = Array.from(pages, (paper, i) => {
      const body = paper.querySelector<HTMLElement>(".zc-word-body")!;
      const extra = paper.offsetHeight - parseFloat(paper.style.minHeight);
      const blocks = groups[i].blocks;
      return extra <= 1 ? [blocks] : paginateWordBlocks(body, blocks, Math.max(100, body.offsetHeight - extra));
    });
    if (result.some((parts) => parts.length > 1)) setMeasured({ source: document, parity, parts: result });
  }, [slices, groups, document, parity]);
  if (!groups.length) return fallback;
  const pageCount = slices ? slices.reduce((sum, x) => sum + x.length, 0) : groups.length;
  if (pageCount > 512) return fallback;
  let pageNumber = sequence?.offset ?? 0,
    repeated = 0,
    images = 0;
  const pages = groups.flatMap(({ blocks, section, start, refs }, group) => {
    const size = child(section, "pgSz")?.a,
      m = child(section, "pgMar")?.a;
    const width = Math.max(170, twip(size?.w, 794)),
      height = Math.max(200, twip(size?.h, 1123));
    const [top, right, bottom, left] = [m?.top, m?.right, m?.bottom, m?.left].map((v, i) =>
      Math.min(twip(v, 90), (i % 2 ? width : height) * 0.4)
    );
    const parts = slices?.[group] ?? [blocks];
    return parts.map((part, i) => {
      const first = start && i === 0;
      pageNumber = first && !sequence
        ? Math.floor(num(child(section, "pgNumType")?.a?.start, pageNumber + 1, 0, 1e6))
        : pageNumber + 1;
      const title = child(section, "titlePg");
      const variant =
        first && title && !["false", "0", "off"].includes(title.a?.val ?? "")
          ? "first"
          : even && pageNumber % 2 === 0
            ? "even"
            : "default";
      const get = (role: string) => {
        const id = refs.get(role + "Reference" + variant);
        const story = id ? stories.get(role + id) : undefined;
        if (story) {
          repeated += story.nodes;
          images += story.images;
        }
        return story?.blocks;
      };
      const header = get("header"),
        footer = get("footer");
      const head = header ? Math.min(top, twip(m?.header, 48)) : top;
      const foot = footer ? Math.min(bottom, twip(m?.footer, 48)) : bottom;
      return (
        <Page.Provider key={group + "-" + i} value={{
          pageNumber: sequence && sequence.offset === undefined ? undefined : pageNumber,
          pageCount: sequence ? sequence.total : pageCount,
        }}>
          <WordFrame.Provider value={{ width, height, top, right, bottom, left, pageNumber }}>
            <Paper width={width}>
              <section
                className="zc-word-page"
                style={{
                  width,
                  minHeight: height,
                  isolation: "isolate",
                  overflow: "clip",
                  padding: [head, right, foot, left].map((v) => v + "px").join(" "),
                }}
              >
                {header && (
                  <div className="zc-word-header" style={{ minHeight: top - head }}>
                    {header}
                  </div>
                )}
                <div className="zc-word-body" style={{ position: "static" }}>
                  {part}
                </div>
                {footer && (
                  <div className="zc-word-footer" style={{ minHeight: bottom - foot }}>
                    {footer}
                  </div>
                )}
              </section>
            </Paper>
          </WordFrame.Provider>
        </Page.Provider>
      );
    });
  });
  // Don't multiply a large repeated part into an unbounded DOM.
  if (repeated > 48000 || images > 64) return fallback;
  return (
    <div ref={host} className="zc-word-pages">
      {pages}
    </div>
  );
}
