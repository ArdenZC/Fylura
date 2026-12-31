import type { CSSProperties } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { child, num } from "./parts";
import { officeColors, fontName } from "./officeColors";

export function sheetStyle(styles: N[]) {
  const { sheet } = officeColors(styles);
  const fonts = styles.find((n) => n.k === "fonts")?.c ?? [];
  const fills = styles.find((n) => n.k === "fills")?.c ?? [];
  const borders = styles.find((n) => n.k === "borders")?.c ?? [];
  const xfs = styles.find((n) => n.k === "cellXfs")?.c ?? [];
  // Cache workbook overrides only. Grid lines and ordinary cell defaults
  // are shared by the table, instead of being written to thousands of nodes.
  type Alignment = "left" | "right" | "center" | "justify";
  const cache = new Map<number, Partial<Record<Alignment, CSSProperties>>>();
  function side(n: N | undefined, axis: string) {
    const edge = child(n, axis),
      kind = edge?.a?.style;
    if (!kind || kind === "none") return undefined;
    const w = kind === "thick" || kind === "double" ? 3 : kind.startsWith("medium") ? 2 : 1;
    const stroke =
      kind === "double"
        ? "double"
        : kind === "dotted" || kind === "hair"
          ? "dotted"
          : kind.toLowerCase().includes("dash")
            ? "dashed"
            : "solid";
    return w + "px " + stroke + " " + (sheet(child(edge, "color")) ?? "#303943");
  }
  return (a: N["a"], value: string | undefined, mergedEnd?: N["a"]) => {
    const idx = num(a?.s);
    const xf = xfs[idx],
      align = child(xf, "alignment")?.a;
    const horizontal = align?.horizontal;
    const numeric = !!value && (!a?.t || a.t === "n") && Number.isFinite(Number(value));
    const textAlign: Alignment = horizontal === "center" || horizontal === "centerContinuous"
      ? "center"
      : horizontal === "right" || horizontal === "left" || horizontal === "justify"
        ? horizontal
        : a?.t === "b" || a?.t === "e" ? "center" : numeric ? "right" : "left";
    let variants = cache.get(idx);
    if (!variants) {
      variants = {};
      cache.set(idx, variants);
    }
    let style = variants[textAlign];
    if (!style) {
      const font = fonts[num(xf?.a?.fontId)],
        fill = child(fills[num(xf?.a?.fillId)], "patternFill");
      const face = fontName(child(font, "name")?.a?.val);
      const border = borders[num(xf?.a?.borderId)];
      const on = (k: string) => !!child(font, k) && !["0", "false", "none"].includes(child(font, k)?.a?.val ?? "");
      const vertical = align?.vertical;
      const wrapped = ["true", "1"].includes(align?.wrapText ?? "");
      const indent = num(align?.indent, 0, 0, 16);
      const size = num(child(font, "sz")?.a?.val, 11, 6, 72);
      const overrides: CSSProperties = {
        textAlign,
        backgroundColor: fill?.a?.patternType === "none" ? undefined : sheet(child(fill, "fgColor")),
        color: sheet(child(font, "color")),
        fontFamily: face ? face + ', "Microsoft YaHei", "PingFang SC", sans-serif' : undefined,
        fontSize: size === 11 ? undefined : size + "pt",
        fontWeight: on("b") ? 700 : undefined,
        fontStyle: on("i") ? "italic" : undefined,
        textDecoration:
          [on("u") ? "underline" : "", on("strike") ? "line-through" : ""].join(" ").trim() || undefined,
        whiteSpace: wrapped ? "pre-wrap" : undefined,
        overflowWrap: wrapped ? "anywhere" : undefined,
        verticalAlign: vertical === "center" ? "middle" : vertical === "top" ? "top" : undefined,
        ...(indent
          ? { [align?.horizontal === "right" ? "paddingRight" : "paddingLeft"]: indent + 0.2 + "em" }
          : {}),
        borderRight: side(border, "right"),
        borderLeft: side(border, "left"),
        borderTop: side(border, "top"),
        borderBottom: side(border, "bottom"),
      };
      style = Object.fromEntries(Object.entries(overrides).filter(([, val]) => val !== undefined));
      variants[textAlign] = style;
    }
    if (!mergedEnd) return style;
    const last = borders[num(xfs[num(mergedEnd.s)]?.a?.borderId)];
    // A merged rectangle can inherit the far corner's borders. Leave the
    // shared style immutable for subsequent cells with the same xf.
    return {
      ...style,
      ...(child(last, "right")?.a?.style && { borderRight: side(last, "right") }),
      ...(child(last, "bottom")?.a?.style && { borderBottom: side(last, "bottom") }),
    };
  };
}
