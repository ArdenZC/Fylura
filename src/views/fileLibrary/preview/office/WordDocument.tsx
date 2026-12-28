import { useContext, useLayoutEffect, useMemo, type CSSProperties, type ReactNode } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { all, child, ink, num } from "./parts";
import { wordNumbering, listChanges, type ListChanges, tableRows, twip, val } from "./wordFlow";
import { WordPages, WordSequence, PageValue, buildWordDocument } from "./WordPages";
import { WordPicture } from "./WordPicture";
import { WordTable } from "./wordPagination";

function runStyle(n?: N): CSSProperties {
  if (!n) return {};
  const style: CSSProperties = {};
  const on = (k: string) => !["0", "false", "off", "none"].includes(val(n, k) ?? "");
  if (child(n, "b")) style.fontWeight = on("b") ? 700 : 400;
  if (child(n, "i")) style.fontStyle = on("i") ? "italic" : "normal";
  if (child(n, "strike") && on("strike")) style.textDecoration = "line-through";
  if (child(n, "u") && on("u")) style.textDecoration = "underline";
  if (val(n, "sz")) style.fontSize = num(val(n, "sz"), 22, 8, 320) / 2 + "pt";
  const color = ink(val(n, "color"));
  if (color) style.color = color;
  if (val(n, "highlight") === "yellow") style.backgroundColor = "#ffef95";
  const font = child(n, "rFonts")?.a;
  const names = [font?.ascii, font?.eastAsia].filter((s) => s && /^[\p{L}\p{N} -]{1,52}$/u.test(s));
  if (names.length) style.fontFamily = names.map((s) => '"' + s + '"').join(",") + ', "SimSun", "Songti SC", serif';
  return style;
}
function paragraphStyle(n?: N): CSSProperties {
  const style: CSSProperties = {};
  const spacing = child(n, "spacing")?.a,
    ind = child(n, "ind")?.a;
  if (child(n, "keepNext"))
    style.breakAfter = ["0", "false", "off"].includes(val(n, "keepNext") ?? "") ? "auto" : "avoid";
  const align = val(n, "jc");
  if (align)
    style.textAlign =
      align === "center" ? "center" : align === "right" ? "right" : align === "both" ? "justify" : "left";
  if (spacing?.before) style.marginTop = twip(spacing.before);
  if (spacing?.after) style.marginBottom = twip(spacing.after);
  if (spacing?.line)
    style.lineHeight = ["exact", "atLeast"].includes(spacing.lineRule)
      ? twip(spacing.line) + "px"
      : num(spacing.line, 240, 120, 1500) / 240;
  if (ind) {
    style.paddingLeft = twip(ind.left);
    style.paddingRight = twip(ind.right);
    style.textIndent = twip(ind.firstLine) - twip(ind.hanging);
  }
  const fill = ink(child(n, "shd")?.a?.fill);
  if (fill) style.backgroundColor = fill;
  return style;
}
function inline(n: N, i: number): ReactNode {
  switch (n.k) {
    case "pageNumber":
    case "pageCount":
      return <PageValue key={i} kind={n.k} />;
    case "t":
      return n.t;
    case "br":
    case "cr":
      return <br key={i} />;
    case "tab":
      return "\t";
    case "drawing":
      return <span key={i}>{n.c?.map(inline)}</span>;
    case "anchor":
    case "inline":
      return <WordPicture key={i} node={n} />;
    case "r":
      if (n.c?.length === 1 && n.c[0].k === "t") return n.c[0].t;
      return (
        <span key={i} style={runStyle(child(n, "rPr"))}>
          {n.c?.map(inline)}
        </span>
      );
    default:
      return null;
  }
}
function makeRenderer(styles: N[], before?: ListChanges, counts?: Map<string, number[]>) {
  const styleMap = new Map(styles.filter((n) => n.k === "style").map((n) => [n.a?.styleId, n]));
  const defaults = styles.find((n) => n.k === "docDefaults");
  const base = {
    ...runStyle(child(child(defaults, "rPrDefault"), "rPr")),
    ...paragraphStyle(child(child(defaults, "pPrDefault"), "pPr")),
  };
  const resolve = (id: string, depth = 0): CSSProperties => {
    const s = styleMap.get(id);
    if (!s || depth > 6) return {};
    const parent = val(s, "basedOn");
    return {
      ...(parent && resolve(parent, depth + 1)),
      ...runStyle(child(s, "rPr")),
      ...paragraphStyle(child(s, "pPr")),
    };
  };
  const paragraphStyles = new Map<string, CSSProperties>();
  const markerFor = wordNumbering(styles, styleMap, before, counts);
  function block(n: N, i: number, inCell = false): ReactNode {
    if (n.k === "p") {
      const props = child(n, "pPr"),
        id = val(props, "pStyle") ?? "Normal";
      const marker = markerFor(props, id);
      let inherited = paragraphStyles.get(id);
      if (!inherited) {
        inherited = { ...base, ...resolve(id) };
        paragraphStyles.set(id, inherited);
      }
      const style = { ...inherited, ...paragraphStyle(props) };
      // Keep the float and its measured height together across automatic page breaks.
      if (all(n, "anchor").some((a) => a.c?.some((v) => v.k.startsWith("wrap") && v.k !== "wrapNone")))
        style.display = "flow-root";
      if (inCell && !child(props, "spacing")) {
        style.marginTop = 0;
        style.marginBottom = 0;
      }
      if (marker) {
        style.paddingLeft = marker.left;
        style.textIndent = -marker.hanging;
      }
      const Heading = /^(title|heading1|标题1)$/i.test(id) ? "h2" : /^(heading2|标题2)$/i.test(id) ? "h3" : "p";
      return (
        <Heading key={i} style={style}>
          {marker && (
            <span className="zc-word-marker" style={{ minWidth: marker.hanging }}>
              {marker.text}
            </span>
          )}
          {n.c?.map(inline)}
          {!n.c?.some((c) => c.k !== "pPr") && <br />}
        </Heading>
      );
    }
    if (n.k === "tbl") {
      const grid = child(n, "tblGrid")?.c ?? [];
      const total = grid.reduce((a, b) => a + twip(b.a?.w), 0);
      const rows = tableRows(n);
      const repeat = rows.findIndex((r) => !r.header);
      return (
        <WordTable
          key={i}
          width={total || "100%"}
          repeat={Math.max(0, repeat)}
          columns={
            <colgroup>
              {grid.map((col, c) => (
                <col key={c} style={{ width: total ? (twip(col.a?.w) / total) * 100 + "%" : undefined }} />
              ))}
            </colgroup>
          }
          rows={rows.map(({ cells, height }, r) => (
            <tr key={r} style={{ height }}>
              {cells.map(({ node, rowSpan, colSpan }, j) => {
                const props = child(node, "tcPr");
                const align = val(props, "vAlign");
                return (
                  <td
                    key={j}
                    colSpan={colSpan}
                    rowSpan={rowSpan}
                    style={{
                      verticalAlign: align === "center" ? "middle" : align === "bottom" ? "bottom" : "top",
                      backgroundColor: ink(child(props, "shd")?.a?.fill),
                    }}
                  >
                    {node.c?.map((n, i) => block(n, i, true))}
                  </td>
                );
              })}
            </tr>
          ))}
        />
      );
    }
    return null;
  }
  return (n: N, i: number) => block(n, i);
}
export function WordDocument({ page, styles, fallback }: { page: N; styles: N[]; fallback: ReactNode }) {
  const { before, lists } = useContext(WordSequence) ?? {};
  const { document, changes } = useMemo(() => {
    const counts = new Map<string, number[]>();
    // Repeated margins must not increment body list counters.
    const document = buildWordDocument(page, makeRenderer(styles, before, counts), makeRenderer(styles));
    return { document, changes: listChanges(before, counts) };
  }, [page, styles, before]);
  useLayoutEffect(() => {
    if (lists) lists.current = changes;
  }, [changes, lists]);
  return <WordPages document={document} fallback={fallback} />;
}
