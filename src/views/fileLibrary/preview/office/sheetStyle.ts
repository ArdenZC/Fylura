import type { CSSProperties } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { child, num } from "./parts";
import { officeColors, fontName } from "./officeColors";

export function sheetStyle(styles: N[], grid: boolean) {
  const { sheet } = officeColors(styles);
  const fonts = styles.find((n) => n.k === "fonts")?.c ?? [];
  const fills = styles.find((n) => n.k === "fills")?.c ?? [];
  const borders = styles.find((n) => n.k === "borders")?.c ?? [];
  const xfs = styles.find((n) => n.k === "cellXfs")?.c ?? [];
  const cache = new Map<number, CSSProperties>();
  function side(n: N | undefined, axis: string) {
    const edge = child(n, axis),
      kind = edge?.a?.style;
    if (!kind || kind === "none")
      return grid && (axis === "right" || axis === "bottom") ? "1px solid #dce2e9" : "none";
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
    let base = cache.get(idx);
    if (!base) {
      const font = fonts[num(xf?.a?.fontId)],
        fill = child(fills[num(xf?.a?.fillId)], "patternFill");
      const face = fontName(child(font, "name")?.a?.val);
      const border = borders[num(xf?.a?.borderId)];
      const on = (k: string) => !!child(font, k) && !["0", "false", "none"].includes(child(font, k)?.a?.val ?? "");
      const vertical = align?.vertical;
      const wrapped = ["true", "1"].includes(align?.wrapText ?? "");
      const indent = num(align?.indent, 0, 0, 16);
      base = {
        backgroundColor: fill?.a?.patternType === "none" ? undefined : sheet(child(fill, "fgColor")),
        color: sheet(child(font, "color")),
        fontFamily: face ? face + ', "Microsoft YaHei", "PingFang SC", sans-serif' : undefined,
        fontSize: num(child(font, "sz")?.a?.val, 11, 6, 72) + "pt",
        fontWeight: on("b") ? 700 : 400,
        fontStyle: on("i") ? "italic" : "normal",
        textDecoration:
          [on("u") ? "underline" : "", on("strike") ? "line-through" : ""].join(" ").trim() || undefined,
        whiteSpace: wrapped ? "pre-wrap" : "pre",
        overflowWrap: wrapped ? "anywhere" : "normal",
        verticalAlign: vertical === "center" ? "middle" : vertical === "top" ? "top" : "bottom",
        ...(indent
          ? { [align?.horizontal === "right" ? "paddingRight" : "paddingLeft"]: indent + 0.2 + "em" }
          : {}),
        borderRight: side(border, "right"),
        borderLeft: side(border, "left"),
        borderTop: side(border, "top"),
        borderBottom: side(border, "bottom"),
      };
      cache.set(idx, base);
    }
    const last = mergedEnd && borders[num(xfs[num(mergedEnd.s)]?.a?.borderId)];
    const horizontal = align?.horizontal;
    const numeric = !!value && (!a?.t || a.t === "n") && Number.isFinite(Number(value));
    const style: CSSProperties = {
      ...base,
      textAlign:
        horizontal === "center" || horizontal === "centerContinuous"
          ? "center"
          : horizontal === "right"
            ? "right"
            : horizontal === "left"
              ? "left"
              : horizontal === "justify"
                ? "justify"
                : a?.t === "b" || a?.t === "e"
                  ? "center"
                  : numeric
                    ? "right"
                    : "left",
    };
    if (child(last, "right")?.a?.style) style.borderRight = side(last, "right");
    if (child(last, "bottom")?.a?.style) style.borderBottom = side(last, "bottom");
    return style;
  };
}
