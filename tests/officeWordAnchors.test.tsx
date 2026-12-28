// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it } from "vitest";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import type { OfficeNode as N } from "../src/types/fileWorkspace";
import { WordDocument } from "../src/views/fileLibrary/preview/office/WordDocument";
import { paginateWordBlocks } from "../src/views/fileLibrary/preview/office/wordPagination";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const section: N = {
  k: "sectPr",
  c: [
    { k: "pgSz", a: { w: "9000", h: "12000" } },
    { k: "pgMar", a: { left: "900", right: "600", top: "1200", bottom: "900" } },
  ],
};
const picture = (props: N[], k = "anchor"): N => ({
  k: "drawing",
  c: [
    {
      k,
      a: { behindDoc: "1", distL: "95250" },
      c: [...props, { k: "extent", a: { cx: "952500", cy: "476250" } }, { k: "blip" }],
    },
  ],
});
const paragraph = (props: N[], ...items: N[]): N => ({
  k: "p",
  c: [
    { k: "pPr", c: props },
    { k: "r", c: [...items, { k: "t", t: "Text" }] },
  ],
});
function show(blocks: N[], styles: N[] = []) {
  const layout = parseOfficeLayout(
    { pages: [{ k: "", c: [...blocks, section] }], styles, incomplete: false },
    "docx"
  );
  act(() => root.render(<WordDocument page={layout.pages[0]} styles={layout.styles} fallback={null} />));
  return Array.from(host.querySelectorAll<HTMLElement>(".zc-word-picture"), (el) => el.style);
}

it("anchors a background to paper and margin coordinates without affecting the line box", () => {
  const [anchor, inline] = show([
    paragraph(
      [],
      picture([
        { k: "positionH", a: { relativeFrom: "page" }, c: [{ k: "align", t: "center" }] },
        { k: "positionV", a: { relativeFrom: "margin" }, c: [{ k: "posOffset", t: "-95250" }] },
        { k: "wrapNone" },
      ]),
      picture([], "inline")
    ),
  ]);
  expect([anchor.position, anchor.left, anchor.top, anchor.zIndex]).toEqual([
    "absolute",
    "250px",
    "70px",
    "-1",
  ]);
  expect([inline.display, inline.width, inline.position]).toEqual(["inline-block", "100px", ""]);
});

it("rejects invalid offsets and unsupported alignments before rendering", () => {
  for (const value of [
    { k: "posOffset", t: "10px" },
    { k: "posOffset", t: "2.5" },
    { k: "posOffset", t: "2147483648" },
    { k: "align", t: "fixed" },
  ]) {
    expect(() => show([paragraph([], picture([{ k: "positionH", c: [value] }]))])).toThrow(
      "preview_office_layout_invalid"
    );
  }
});

it("refuses position text outside drawing axes", () => {
  expect(() => show([paragraph([], picture([{ k: "align", t: "left" }]))])).toThrow(
    "preview_office_layout_invalid"
  );
});

it("mirrors outside alignment on even pages and retains the paragraph-relative shift", () => {
  const photo = picture([
    { k: "positionH", a: { relativeFrom: "column" }, c: [{ k: "align", t: "outside" }] },
    { k: "positionV", a: { relativeFrom: "paragraph" }, c: [{ k: "posOffset", t: "190500" }] },
    { k: "wrapNone" },
  ]);
  const [first, second] = show([paragraph([], photo), paragraph([{ k: "pageBreakBefore" }], photo)]);
  expect([first.left, second.left]).toEqual(["460px", "60px"]);
  expect([second.top, second.transform]).toEqual(["", "translate(0px, 20px)"]);
});

it("reserves the declared text gap and prevents a wrapping photo from escaping its paragraph", () => {
  const [image] = show([
    paragraph(
      [],
      picture([
        { k: "positionH", a: { relativeFrom: "margin" }, c: [{ k: "align", t: "right" }] },
        { k: "wrapSquare", a: { wrapText: "left" } },
      ])
    ),
  ]);
  expect([image.cssFloat, image.marginLeft, image.marginRight]).toEqual(["right", "10px", "0px"]);
  expect(host.querySelector("p")?.style.display).toBe("flow-root");
});

it("keeps signed offsets into the margin and maps tight contours onto the image box", () => {
  const [image] = show([
    paragraph(
      [],
      picture([
        { k: "positionH", a: { relativeFrom: "column" }, c: [{ k: "posOffset", t: "-95250" }] },
        { k: "positionV", a: { relativeFrom: "paragraph" }, c: [{ k: "posOffset", t: "-19050" }] },
        {
          k: "wrapTight",
          c: [
            {
              k: "wrapPolygon",
              c: [
                { k: "start", a: { x: "10800", y: "0" } },
                { k: "lineTo", a: { x: "21600", y: "21600" } },
                { k: "lineTo", a: { x: "0", y: "21600" } },
              ],
            },
          ],
        },
      ])
    ),
  ]);
  expect([image.marginLeft, image.marginTop]).toEqual(["-10px", "-2px"]);
  expect(image.shapeOutside).toBe("polygon(50.000% 0.000%, 100.000% 100.000%, 0.000% 100.000%) border-box");
});

it("honors inherited keepNext, its explicit override, and chains longer than a page", () => {
  const style = { k: "pStyle", a: { val: "Heading1" } };
  show(
    [
      paragraph([]),
      paragraph([style]),
      paragraph([style]),
      paragraph([style, { k: "keepNext", a: { val: "0" } }]),
      paragraph([]),
    ],
    [{ k: "style", a: { styleId: "Heading1" }, c: [{ k: "pPr", c: [{ k: "keepNext" }] }] }]
  );
  const body = host.querySelector<HTMLElement>(".zc-word-body")!;
  Array.from(body.children).forEach((el, i) =>
    Object.defineProperties(el, {
      offsetTop: { value: i * 32 },
      offsetHeight: { value: 30 },
    })
  );
  const blocks = ["a", "b", "c", "d", "e"];
  expect(paginateWordBlocks(body, blocks, 100)).toEqual([["a"], ["b", "c", "d"], ["e"]]);
  expect(paginateWordBlocks(body, blocks, 64)).toEqual([["a", "b"], ["c", "d"], ["e"]]);
});

it("reserves the whole bitmap when its wrap contour would bury text under opaque pixels", () => {
  const art = picture([
    {
      k: "wrapThrough",
      c: [{
        k: "wrapPolygon",
        c: [
          { k: "start", a: { x: "7000", y: "7000" } },
          { k: "lineTo", a: { x: "12500", y: "7000" } },
          { k: "lineTo", a: { x: "12500", y: "12500" } },
        ],
      }],
    },
  ]);
  art.c![0].c!.at(-1)!.a = { token: "preview-asset-pic", mime: "image/png" };
  const [image] = show([paragraph([], art)]);
  expect(image.cssFloat).toBe("left");
  expect(image.shapeOutside).toBeFalsy();
});

it("keeps group coordinates and rotates numeric custom paths on floating Word drawings", () => {
  const ext = { k: "ext", a: { cx: "190500", cy: "95250" } };
  const transform = { k: "xfrm", a: { rot: "8100000" }, c: [ext] };
  const ink = { k: "solidFill", c: [{ k: "srgbClr", a: { val: "335577" } }] };
  const group = {
    k: "grpSpPr",
    c: [{ k: "xfrm", c: [{ ...ext, k: "chExt" }] }],
  };
  const art = {
    k: "anchor",
    c: [
      { k: "wrapNone" }, group,
      { k: "spPr", c: [transform, { k: "prstGeom", a: { prst: "ellipse" } }, ink] },
      { k: "spPr", c: [transform, { k: "custGeom", c: [{ k: "path", t: "M 0 0 L 95250 95250 Z" }] }, ink] },
    ],
  };
  show([paragraph([], art)]);
  const path = host.querySelector(".zc-word-picture path");
  expect(path?.getAttribute("d")).toBe("M 0.00 0.00 L 10.00 10.00 Z");
  expect(path?.parentElement?.getAttribute("transform")).toContain("rotate(135)");
  expect(host.querySelector(".zc-word-picture ellipse")?.getAttribute("ry")).toBe("5");
  expect(path?.parentElement?.getAttribute("fill")).toBe("#335577");
});

it("rotates the wrap contour with the drawing and reserves room for the protruding tip", () => {
  const shape: N = {
    k: "spPr",
    c: [
      { k: "xfrm", a: { rot: "8100000" } },
      { k: "prstGeom", a: { prst: "rect" } },
      { k: "solidFill", c: [{ k: "srgbClr", a: { val: "123456" } }] },
    ],
  };
  const points = ["start", "lineTo", "lineTo"].map((k, i) => ({
    k,
    a: { x: i ? "21600" : "0", y: i === 2 ? "21600" : "0" },
  }));
  const [image] = show([paragraph([], {
    k: "anchor",
    c: [
      { k: "extent", a: { cx: "952500", cy: "952500" } },
      { k: "wrapTight", c: [{ k: "wrapPolygon", c: points }] },
      shape,
    ],
  })]);
  expect(image.shapeOutside).toContain("120.711% 50.000%");
  expect(parseFloat(image.marginRight)).toBeGreaterThan(20);
});
