import type { OfficeLayout, OfficeNode } from "../types/fileWorkspace";

// Mirrors the output vocabulary in content/office_visual.rs. Relationship
// targets and the original XML are never part of a webview layout.
const kinds = new Set(
  `p r t br tab cr pPr rPr pStyle jc spacing ind b i u sz rFonts color highlight shd strike sectPr pgSz pgMar
titlePg headerReference footerReference evenAndOddHeaders vAlign pgNumType header footer pageNumber pageCount numberLevel
positionH positionV posOffset align wrapNone wrapSquare wrapTight wrapThrough wrapTopAndBottom wrapPolygon start lineTo keepNext
pageBreakBefore lastRenderedPageBreak tbl tr tc gridCol tcW tcPr gridSpan tblGrid tblPr trPr trHeight vMerge tblHeader
style basedOn docDefaults rPrDefault pPrDefault numPr ilvl numId inline anchor extent blip srcRect sldSz sp
grpSp pic spPr xfrm txXfrm off ext chOff chExt txBody bodyPr solidFill srgbClr schemeClr latin ea ph bg bgPr
graphicFrame defRPr prstGeom aStyle col row c mergeCell drawing absoluteAnchor pos oneCellAnchor twoCellAnchor from to colOff
rowOff workbookPr numFmt cellXfs xf fills fill patternFill fgColor fonts font alignment layout master themeColor
sheetFormatPr sheetView pane borders border left right top bottom name grpSpPr ln noFill alpha lumMod lumOff shade tint fillRef lnRef fontRef
buChar buNone spcBef spcAft lnSpc spcPts spcPct titleStyle bodyStyle lstStyle lvl1pPr lvl2pPr lvl3pPr lvl4pPr lvl5pPr lvl6pPr lvl7pPr lvl8pPr lvl9pPr
cxnSp headEnd tailEnd prstDash gradFill gs lin buAutoNum normAutofit custGeom path moveTo lnTo cubicBezTo quadBezTo close pt
hideMaster mapColor alphaModFix vector vectorPath vectorLinear vectorRadial vectorStop chart plot axis series categories values coordinates diagram item`
    .trim()
    .split(/\s+/)
);
const attributes = new Set(
  `val type styleId w h cx cy x y left right top bottom before after line firstLine hanging lineRule ascii
eastAsia fill color embed id idx sz b i u algn anchor prst lvl typeface l t r s min max width ht ref date1904
numFmtId formatCode fontId fillId horizontal rgb hidden vertAlign rot header footer start
defaultColWidth defaultRowHeight showGridLines xSplit ySplit state borderId style vertical wrapText indent theme indexed tint
patternType lIns tIns rIns bIns marL marR marT marB char flipH flipV gridSpan rowSpan hMerge vMerge
vert baseline startAt spc numCol spcCol fontScale rtl pos ang wrap legend grouping labels parent gap smooth dir
useBgFill amt rotX rotY depthPercent hPercent perspective rAngAx gapDepth wireframe explosion marker overlap behindDoc relativeFrom distT distB distR distL`
    .trim()
    .split(/\s+/)
);

const vectorAttributes: Record<string, string[]> = {
  vector: ["x", "y", "w", "h"],
  vectorPath: ["stroke", "fill", "type", "width", "opacity", "gradient"],
  vectorLinear: ["x1", "x2", "y1", "y2"],
  vectorRadial: ["cx", "cy", "r"],
  vectorStop: ["color", "offset", "opacity"],
};

function numeric(value: string, min = -1e7, max = 1e7) {
  return /^-?\d+(?:\.\d+)?$/.test(value) && +value >= min && +value <= max;
}

function checkVector(n: OfficeNode) {
  const { k, a, c } = n;
  if (!a) invalid();
  if (k === "vectorStop") {
    if (
      !/^#[0-9a-fA-F]{6}$/.test(a.color) ||
      !numeric(a.offset, 0, 1) ||
      !numeric(a.opacity, 0, 1) ||
      c !== undefined
    ) invalid();
  } else if (k === "vectorLinear" || k === "vectorRadial") {
    if (
      !vectorAttributes[k].every((key) => numeric(a[key])) ||
      (k === "vectorRadial" && +a.r <= 0) ||
      !c?.length ||
      c.length > 16 ||
      c.some((v) => v.k !== "vectorStop")
    ) invalid();
  } else if (k === "vector") {
    if (
      ![a.x, a.y, a.w, a.h].every((v) => numeric(v)) ||
      !(+a.w >= 0.001 && +a.h >= 0.001 && +a.w / +a.h >= 0.001 && +a.w / +a.h <= 1000) ||
      !c?.length ||
      c.length > 128
    ) invalid();
    // The leading definitions belong only to this drawing. Paint references
    // are zero-based indices, never document-supplied URLs or element IDs.
    const first = c.findIndex((v) => v.k === "vectorPath");
    if (first < 0 || first > 16) invalid();
    for (const [i, child] of c.entries()) {
      if (i < first) {
        if (child.k !== "vectorLinear" && child.k !== "vectorRadial") invalid();
      } else {
        const index = child.a?.gradient;
        if (child.k !== "vectorPath" ||
          (index !== undefined && (!/^(0|[1-9]\d?)$/.test(index) || +index >= first || child.a?.fill !== "none")))
          invalid();
      }
    }
  }
}

function invalid(): never {
  throw new Error("preview_office_layout_invalid");
}

function fields(value: unknown, keys: readonly string[]): Record<string, unknown> {
  if (
    !value ||
    typeof value !== "object" ||
    Array.isArray(value) ||
    Object.keys(value).some((key) => !keys.includes(key))
  )
    invalid();
  return value as Record<string, unknown>;
}

export function parseOfficeLayout(value: unknown, language?: "pptx" | "docx" | "xlsx"): OfficeLayout {
  return readLayout(value, language, false);
}

export type OfficePartResult = { text: string; partial: boolean; office?: OfficeLayout };

export function parseSlideAsset(mediaType: string, bytes: Uint8Array) {
  return parsePartAsset(mediaType, bytes, "pptx");
}

export function parseWordAsset(mediaType: string, bytes: Uint8Array) {
  return parsePartAsset(mediaType, bytes, "docx");
}

function parsePartAsset(mediaType: string, bytes: Uint8Array, format: "pptx" | "docx"): OfficePartResult {
  const expected = format === "pptx" ? "application/vnd.fylura.slide+json" : "application/vnd.fylura.word+json";
  if (mediaType !== expected || !bytes.length || bytes.length > 2 * 1024 * 1024)
    invalid();
  const decoded: unknown = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  const { text, partial, office } = fields(decoded, ["text", "partial", "office"]);
  if (typeof text !== "string" || text.length > 65536 || typeof partial !== "boolean") invalid();
  return { text, partial, office: office === null ? undefined : readLayout(office, format, true) };
}

function readLayout(value: unknown, language: string | undefined, singlePart: boolean): OfficeLayout {
  const { pages, styles, incomplete, slideTokens, wordTokens } = fields(value, [
    "pages", "styles", "incomplete", "slideTokens", "wordTokens",
  ]);
  if ((slideTokens !== undefined && language !== "pptx") ||
      (wordTokens !== undefined && language !== "docx")) invalid();
  const tokens = language === "docx" ? wordTokens : slideTokens;
  if (tokens !== undefined && (
    singlePart || !Array.isArray(tokens) || tokens.length < 2 || tokens.length > 512 ||
    tokens.some(token => typeof token !== "string" || !/^preview-asset-page-[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(token)) ||
    new Set(tokens).size !== tokens.length
  )) invalid();
  const paged = singlePart || tokens !== undefined;
  if (
    !Array.isArray(pages) ||
    pages.length < 1 ||
    pages.length > 80 ||
    (paged && pages.length !== 1) ||
    !Array.isArray(styles) ||
    typeof incomplete !== "boolean"
  )
    invalid();

  const multiPage = paged || pages.length > 1;
  let nodes = 0,
    pictures = 0,
    selectors = 0,
    chars = 0;
  function charge(length: number) {
    chars += length;
    if (chars > 1024 * 1024) invalid();
  }
  function node(value: unknown, depth: number, parent?: string): OfficeNode {
    if (depth > 64 || ++nodes > 100_000) invalid();
    const { k, a, c, t } = fields(value, ["k", "a", "c", "t"]);
    if (typeof k !== "string" || (depth === 0 ? k !== "" : !kinds.has(k))) invalid();
    charge(k.length + 8);
    if (["vectorPath", "vectorLinear", "vectorRadial"].includes(k) && parent !== "vector") invalid();
    if (k === "vectorStop" && parent !== "vectorLinear" && parent !== "vectorRadial") invalid();
    if (k === "vector" && (parent !== "blip" || ++pictures > 64)) invalid();
    const result: OfficeNode = { k };
    if (a !== undefined) {
      if (k === "blip") {
        const { token, mime } = fields(a, ["token", "mime"]);
        if (
          typeof token !== "string" ||
          !/^preview-asset-[a-zA-Z0-9-]{1,128}$/.test(token) ||
          (token.startsWith("preview-asset-slide-")
            ? (language !== undefined && language !== "pptx" && !(language === "docx" && paged)) ||
              !multiPage ||
              !/^preview-asset-slide-[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(token) ||
              ++selectors > 256
            : paged || token.startsWith("preview-asset-page-") || ++pictures > 64) ||
          (mime !== "image/png" && mime !== "image/jpeg")
        )
          invalid();
        result.a = { token, mime };
      } else {
        if (!a || typeof a !== "object" || Array.isArray(a)) invalid();
        const validated: Record<string, string> = {};
        for (const [key, v] of Object.entries(a)) {
          const known = vectorAttributes[k]?.includes(key) ?? attributes.has(key);
          if (!known || typeof v !== "string" || v.length > 256) invalid();
          charge(key.length + v.length);
          validated[key] = v;
        }
        result.a = validated;
      }
    }
    if (k === "vectorPath") {
      const attr = result.a;
      const paint = /^(none|#[0-9a-fA-F]{6})$/;
      if (
        !attr ||
        !paint.test(attr.fill) ||
        !paint.test(attr.stroke) ||
        !numeric(attr.width, 0, 4096) ||
        (attr.type !== undefined && attr.type !== "even") ||
        (attr.opacity !== undefined && !numeric(attr.opacity, 0, 1)) ||
        typeof t !== "string" ||
        t.length > 8192 ||
        !/^M[MLCcQHVZA0-9. +\-]+$/.test(t) ||
        c !== undefined
      )
        invalid();
      charge(t.length);
      result.t = t;
    } else if (k === "path" && t !== undefined) {
      if (
        parent !== "custGeom" ||
        typeof t !== "string" ||
        t.length > 32768 ||
        !/^M [MLCQZ0-9 -]+$/.test(t) ||
        c !== undefined
      )
        invalid();
      charge(t.length);
      result.t = t;
    } else if (k === "posOffset" || k === "align") {
      if (
        (parent !== "positionH" && parent !== "positionV") ||
        c !== undefined ||
        typeof t !== "string" ||
        (k === "align"
          ? !["left", "right", "center", "inside", "outside", "top", "bottom"].includes(t)
          : !/^-?\d{1,10}$/.test(t) || +t < -2147483648 || +t > 2147483647)
      )
        invalid();
      charge(t.length);
      result.t = t;
    } else if (t !== undefined) {
      if (typeof t !== "string" || !["t", "row", "col", "rowOff", "colOff"].includes(k)) invalid();
      charge(t.length);
      result.t = t;
    }
    if (c !== undefined) {
      if (!Array.isArray(c) || c.length > 100_000 - nodes) invalid();
      result.c = c.map((item) => node(item, depth + 1, k));
    }
    if (
      k === "blip" &&
      result.c?.some((v) => v.k === "vector") &&
      (a !== undefined || result.c.filter((v) => v.k === "vector").length !== 1)
    )
      invalid();
    if (vectorAttributes[k]) checkVector(result);
    return result;
  }
  if (styles.length > 24_000) invalid();
  return {
    pages: pages.map((page) => node(page, 0)),
    styles: styles.map((style) => node(style, 1)),
    incomplete,
    ...(tokens && (language === "docx" ? { wordTokens: tokens } : { slideTokens: tokens })),
  };
}
