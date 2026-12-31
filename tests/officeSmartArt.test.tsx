// @vitest-environment happy-dom
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import type { OfficeNode as N } from "../src/types/fileWorkspace";
import { Diagram } from "../src/views/fileLibrary/preview/office/Diagram";
import { officeColors } from "../src/views/fileLibrary/preview/office/officeColors";

const draw = officeColors([
  { k: "themeColor", a: { type: "accent5", val: "123456" } },
  { k: "themeColor", a: { type: "lt2", val: "AAAAAA" } },
]).drawing;
const item = (t: string, a: N["a"] = {}): N => ({ k: "item", a, c: [{ k: "t", t }] });
const fill: N = {
  k: "solidFill",
  c: [{ k: "schemeClr", a: { val: "bg2" }, c: [{ k: "lumMod", a: { val: "90000" } }] }],
};
const off: N = { k: "off", a: { x: "95250", y: "190500" } };
const ext: N = { k: "ext", a: { cx: "190500", cy: "381000" } };
function show(type: string, c: N[], dir = "norm", width = 560, hints: N["a"] = {}) {
  const diagram: N = { k: "diagram", a: { type, dir, color: "accent5", ...hints }, c: [fill, ...c] };
  const node = parseOfficeLayout({ pages: [{ k: "", c: [diagram] }], styles: [], incomplete: true })
    .pages[0].c![0];
  const shapes: N[] = [];
  const host = document.createElement("div");
  host.innerHTML = renderToStaticMarkup(
    <Diagram node={node} width={width} height={200} draw={draw} shape={(n) => {
      shapes.push(n);
      return null;
    }} />
  );
  const frame = (id: number) => host.querySelector<HTMLElement>(`[data-smart-label="${id}"]`)!.parentElement!;
  return { host, shapes, frame };
}

it("uses the diagram background and preserves the cached brace and its caption", () => {
  const saved: N = {
    k: "sp",
    c: [{
      k: "spPr",
      c: [
        { k: "xfrm", c: [off, ext] },
        { k: "prstGeom", a: { prst: "leftBrace" } },
        { k: "ln", c: [{ k: "solidFill", c: [{ k: "schemeClr", a: { val: "accent5" } }] }] },
      ],
    }],
  };
  const caption = { k: "sp", c: [{ k: "txBody", c: [{ k: "p" }, { k: "p" }] }] };
  const { host, shapes } = show("", [saved, caption]);
  expect(host.querySelector('[data-diagram="saved"]')?.getAttribute("style")).toContain("153, 153, 153");
  expect(host.querySelector("path")?.getAttribute("stroke")).toBe("#123456");
  expect(shapes).toEqual([caption]);
});

it.each(["rightArrow", "roundRect"])("keeps the cached text box separate from its %s", (prst) => {
  const body = { k: "txBody", c: [{ k: "p" }, { k: "p" }] };
  const props = { k: "spPr", c: [{ k: "prstGeom", a: { prst } }] };
  const { shapes } = show("", [{ k: "sp", c: [props, body, off, ext] }]);
  expect(shapes).toHaveLength(2);
  expect(shapes[0].c).not.toContainEqual(body);
  expect(shapes[1].c).toContainEqual(body);
  expect(shapes[1].c?.[0].c?.[0]).toEqual({ k: "xfrm", c: [off, ext] });
});

it("mirrors the connected ellipses, keeping captions ordered and visible at narrow widths", () => {
  const values = [item("B", { idx: "1" }), item("A", { idx: "0" }), item("C", { idx: "2" })];
  const { host, frame } = show("curvedChain", values, "rev", 260);
  expect(host.querySelector('[role="img"]')?.getAttribute("aria-label")).toContain("A · B · C");
  expect(host.querySelectorAll("path")).toHaveLength(2);
  expect(host.querySelector("path")?.getAttribute("d")).toContain("C");
  expect(host.querySelector("svg")?.style.transform).toBe("scaleX(-1)");
  expect(parseFloat(frame(1).style.left)).toBeGreaterThan(parseFloat(frame(0).style.left));
  for (const { style } of host.querySelectorAll<HTMLElement>(".zc-smart-frame")) {
    expect(parseFloat(style.left)).toBeGreaterThanOrEqual(-0.001);
    expect(parseFloat(style.left) + parseFloat(style.width)).toBeLessThanOrEqual(260.001);
  }
  expect(show("custom", values).host.querySelector('[data-diagram="structure"]')).toBeTruthy();
});

it("draws the center cycle and centers the last row of a reversed five-block grid", () => {
  const values = ["A", "B", "C", "D"].map((s) => item(s));
  const matrix = show("matrix", values, "rev");
  expect(matrix.host.querySelectorAll("svg g")).toHaveLength(2);
  const { frame } = show("blocks", [...values, item("E")], "rev");
  expect(parseFloat(frame(0).style.left)).toBeGreaterThan(parseFloat(frame(1).style.left));
  expect(parseFloat(frame(4).style.top)).toBeGreaterThan(parseFloat(frame(3).style.top));
  expect(parseFloat(frame(4).style.left) + parseFloat(frame(4).style.width) / 2).toBeCloseTo(280);
});

it("respects per-node type size, emphasis and breaks inside one grouped caption", () => {
  const values = [
    item("Heading", { sz: "1800", b: "1" }),
    item("Line 1\nLine 2", { parent: "0", sz: "1200", b: "false", i: "true" }),
  ];
  const { frame } = show("blocks", values);
  const caption = frame(0).querySelector<HTMLElement>("[data-smart-label]")!;
  const [heading, detail] = caption.querySelectorAll<HTMLElement>("span");
  expect(caption.textContent).toBe("Heading\n• Line 1\nLine 2");
  expect(heading.style.fontWeight).toBe("700");
  expect(heading.style.fontSize).toBe("24px");
  expect(detail.style.fontSize).toBe("16px");
  expect(detail.style.fontWeight).toBe("400");
  expect(detail.style.fontStyle).toBe("italic");
});

it("fits large SmartArt type into narrow cells and ignores invalid size hints", () => {
  const { frame } = show("blocks", [
    item("A substantially longer heading", { sz: "28000" }),
    item("Short", { sz: "NaN" }),
  ], "norm", 100);
  expect(parseFloat(frame(0).style.fontSize)).toBeLessThan(12);
  expect(frame(1).querySelector<HTMLElement>("[data-smart-label] > span")!.style.fontSize).toBe("");
});

it("stacks increasing arrows over their own ordered captions and mirrors only the geometry", () => {
  const values = [
    item("One"),
    item("Second", { parent: "0", idx: "1" }),
    item("First", { parent: "0", idx: "0" }),
    item("Two"),
    item("Three"),
    item("Four"),
    item("Last", { parent: "5" }),
  ];
  const { host, frame } = show("increasingArrows", values);
  expect(host.querySelectorAll("polygon")).toHaveLength(4);
  expect(frame(2).textContent).toBe("• First\n• Second");
  expect(parseFloat(frame(5).style.top)).toBeGreaterThan(parseFloat(frame(3).style.top));
  expect(parseFloat(frame(6).style.top)).toBeCloseTo(200 * 0.2821 * 1.773);
  const reversed = show("increasingArrows", values, "rev", 280);
  expect(reversed.host.querySelector("svg")?.style.transform).toBe("scaleX(-1)");
  expect(parseFloat(reversed.frame(0).style.left)).toBeGreaterThan(parseFloat(reversed.frame(5).style.left));
  for (const { style } of reversed.host.querySelectorAll<HTMLElement>(".zc-smart-frame")) {
    expect(parseFloat(style.top) + parseFloat(style.height)).toBeLessThanOrEqual(200.001);
    expect(style.transform).toBe("");
  }
  expect(show("increasingArrows", [item("Solo")]).host.querySelectorAll("polygon")).toHaveLength(1);
});

it.each([
  { outer: "0", inner: "16200000", expected: "16200000" },
  { outer: "16200000", inner: "5400000", expected: undefined },
  { outer: "2920877", inner: "-5400000", expected: "-2479123" },
])("projects shape rotation $outer with an independent caption angle $inner", ({ outer, inner, expected }) => {
  const props = { k: "spPr", c: [{ k: "xfrm", a: { rot: outer } }] };
  const tx = { k: "txXfrm", a: { rot: inner }, c: [off, ext] };
  const { shapes } = show("", [{ k: "sp", c: [props, tx, { k: "txBody", c: [{ k: "p" }] }] }]);
  expect(shapes).toHaveLength(2);
  expect(shapes[0].c?.[0]).toEqual(props);
  const label = shapes[1].c?.[0].c?.[0];
  expect(label?.a?.rot).toBe(expected);
  expect(label?.c).toEqual([off, ext]);
});

// Sixteen inward arrows exercise both sides of each quarter turn, including
// the positions where the upright and gravity modes diverge.
it.each([
  { labels: "upr", expected: [45, -22.5, 0, 22.5, -45, 0, 0] },
  { labels: "none", expected: [45, 67.5, 90, 112.5, 135, -180, -90] },
  { labels: "grav", expected: [45, 67.5, 90, -67.5, -45, 0, -90] },
  { labels: "unknown", expected: [0, 0, 0, 0, 0, 0, 0] },
])("turns arrow captions in $labels mode independently of their shapes", ({ labels, expected }) => {
  const values = Array.from("abcdefghijklmnop", (letter) => item(letter));
  const { frame } = show("arrows", values, "norm", 260, { labels });
  const indices = [2, 3, 4, 5, 6, 8, 12];
  for (const [i, id] of indices.entries()) {
    const caption = frame(id);
    const arrow = caption.previousElementSibling as HTMLElement;
    expect(caption.textContent).toBe(values[id].c![0].t);
    expect(arrow.style.transform).toBe("rotate(" + id * 22.5 + "deg)");
    expect(caption.style.transform).toBe(expected[i] ? "rotate(" + expected[i] + "deg)" : "");
  }
});

it("mirrors a two-arrow pair without reversing its first caption or placing the tips outside", () => {
  const values = [item("A"), item("B")];
  for (const dir of ["norm", "rev"]) {
    const { frame } = show("arrows", values, dir, 220, { labels: "none" });
    const left = frame(dir === "norm" ? 0 : 1);
    const right = frame(dir === "norm" ? 1 : 0);
    expect(left.style.transform).toBe("rotate(-90deg)");
    expect(right.style.transform).toBe("rotate(90deg)");
    expect(parseFloat(left.style.left)).toBeLessThan(parseFloat(right.style.left));
    for (const caption of [left, right]) {
      const { style } = caption.previousElementSibling as HTMLElement;
      expect(parseFloat(style.left)).toBeGreaterThanOrEqual(0);
      expect(parseFloat(style.left) + parseFloat(style.width)).toBeLessThanOrEqual(220);
    }
  }
});

it.each([{ dir: "norm", rot: "-90" }, { dir: "rev", rot: "90" }])(
  "rotates only horizontal hierarchy roots and fits the $dir labels to their own branches",
  ({ dir, rot }) => {
    // Four root nodes with unequal subtree widths, including a leaf root.
    const values = [
      item("One"), item("A", { parent: "0" }), item("B", { parent: "0" }),
      item("Two"), item("D", { parent: "3" }), item("E", { parent: "3" }),
      item("Three"), item("Four"), item("F", { parent: "7" }),
      item("C", { parent: "0" }), item("G", { parent: "7" }),
    ];
    const { host, frame } = show("horizontalTree", values, dir, 210, { rot });
    expect(host.querySelectorAll("path")).toHaveLength(7);
    let bottom = 0;
    for (const i of [0, 3, 6, 7]) {
      const { style } = frame(i);
      expect(style.transform).toBe("rotate(" + rot + "deg)");
      const center = parseFloat(style.top) + parseFloat(style.height) / 2;
      const half = parseFloat(style.width) / 2;
      expect(center - half).toBeGreaterThan(bottom);
      bottom = center + half;
      expect(bottom).toBeLessThanOrEqual(200);
    }
    expect(parseFloat(frame(0).style.width)).toBeCloseTo(3 * parseFloat(frame(6).style.width));
    for (const i of [1, 2, 4, 5, 8, 9, 10]) expect(frame(i).style.transform).toBe("");
    expect(show("horizontalTree", values, dir, 210, { rot: "45" }).frame(0).style.transform).toBe("");
    expect(show("organization", values, dir, 210, { rot }).frame(0).style.transform).toBe("");
  }
);

it("fits picture columns to the densest list and respects explicit bullet choices", () => {
  const omit = item("Plain", { parent: "0", algn: "l" });
  omit.c!.push({ k: "buNone" });
  const values = [
    item("A"), omit, item("Star", { parent: "0", char: "✦" }), item("B"),
    ...Array.from({ length: 20 }, (_, i) => item("B" + i, { parent: "3" })),
  ];
  const { frame } = show("pictureColumns", values);
  expect(frame(1).textContent).toBe("Plain\n✦ Star");
  expect(frame(1).style.textAlign).toBe("left");
  expect(frame(1).style.fontSize).toBe(frame(4).style.fontSize);
  expect(frame(4).textContent).toContain("B19");
  expect(parseFloat(frame(4).style.fontSize) * 20 * 1.12).toBeLessThanOrEqual(parseFloat(frame(4).style.height));
  expect(parseFloat(frame(0).style.fontSize)).toBeGreaterThan(parseFloat(frame(1).style.fontSize));
});

it("follows validated template font limits and the theme fills of individual presentation nodes", () => {
  const { frame } = show("blocks", [item("A")], "norm", 720, { sz: "6500" });
  expect(parseFloat(frame(0).style.fontSize)).toBeCloseTo(6500 / 75);
  const fills = show("increasingArrows", [item("A", {color: "accent1"}), item("B", {color: "accent5"})]);
  const arrows = fills.host.querySelectorAll("polygon");
  expect(arrows[1].getAttribute("fill")).toBe("#123456");
  expect(arrows[0].getAttribute("fill")).not.toBe("#123456");
});

it.each(["boxList","pictureRows","groupedProcess"])("keeps %s captions together without an empty image gutter", (kind) => {
  const values = [item("Title"),item("Detail", {parent: "0"}),item("Alone")];
  const { host,frame } = show(kind, values, "rev", 190);
  expect(host.querySelector('[data-diagram="template"]')).toBeTruthy();
  expect(parseFloat(frame(2).style.width)).toBeCloseTo(190);
  expect(host.textContent).toContain("Detail");
});
