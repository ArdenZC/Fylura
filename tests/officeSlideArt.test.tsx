// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, it, expect, vi } from "vitest";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import type { OfficeNode as N } from "../src/types/fileWorkspace";
import { Diagram } from "../src/views/fileLibrary/preview/office/Diagram";
import { Slide } from "../src/views/fileLibrary/preview/office/Slide";
import { Picture } from "../src/views/fileLibrary/preview/office/parts";
import { smartTree } from "../src/views/fileLibrary/preview/office/smartTree";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
let host: HTMLDivElement, root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

const page = (...c: N[]) =>
  parseOfficeLayout({ pages: [{ k: "", c }], styles: [], incomplete: false }).pages[0];
const path: N = {
  k: "vectorPath",
  a: { fill: "none", stroke: "#102030", width: "1", type: "even" },
  t: "M0 0L12 12",
};
const vector: N = { k: "vector", a: { x: "0", y: "0", w: "12", h: "12" }, c: [path] };
const picture = (v = vector): N => ({ k: "blip", c: [v] });
const token = { mime: "image/png", token: "preview-asset-123" };

it("labels an unavailable illustration without adding text to document search", () => {
  act(() => root.render(<Picture node={{ k: "blip" }} />));
  const missing = host.querySelector('[role="img"]');
  expect(missing?.getAttribute("aria-label")).toContain("Image unavailable");
  expect(missing?.getAttribute("title")).toBe(missing?.getAttribute("aria-label"));
  expect(host.textContent).toBe("▧");
  expect(host.querySelector("img")).toBeNull();
});

it("draws projected paths with native crop, opacity and winding without requesting an image", () => {
  vi.stubGlobal("IntersectionObserver", undefined);
  const node = page({
    k: "pic",
    c: [
      { k: "blip", c: [vector, { k: "alphaModFix", a: { amt: "50000" } }] },
      { k: "srcRect", a: { l: "20000" } },
    ],
  });
  act(() => root.render(<Picture node={node} />));
  const svg = host.querySelector("svg")!;
  expect(svg.getAttribute("viewBox")).toBe("0 0 12 12");
  expect(svg.style.left).toBe("-25%");
  expect(svg.style.opacity).toBe("0.5");
  expect(svg.querySelector("path")?.getAttribute("fill-rule")).toBe("evenodd");
  expect(svg.querySelector("path")?.getAttribute("stroke")).toBe("#102030");
  expect(host.querySelector("img")).toBeNull();
});

it("rejects arbitrary paint, raw markup, invalid geometry, misplaced paths and mixed assets", () => {
  const painted = (fill: string) => ({ ...path, a: { ...path.a, fill } });
  for (const bad of [
    painted("url(https://example.invalid/a)"),
    painted("var(--text)"),
    { ...path, t: "<svg/>" },
    { ...path, t: "M0 0a1 1 0 0 0 1 1" },
    { ...path, a: { ...path.a, width: "Infinity" } },
    { ...path, a: { ...path.a, onclick: "ignored" } },
  ]) {
    expect(() => page(picture({ ...vector, c: [bad] }))).toThrow("preview_office_layout_invalid");
  }
  for (const bad of [
    vector,
    path,
    { ...picture(), a: token },
    picture({ ...vector, a: { ...vector.a, h: "0" } }),
    picture({ ...vector, c: Array(129).fill(path) }),
    { k: "sp", a: { stroke: "none" } },
  ]) {
    expect(() => page(bad)).toThrow("preview_office_layout_invalid");
  }
  const batch = Array(63).fill({ k: "blip", a: token });
  expect(page(...batch, picture()).c?.length).toBe(64);
  expect(() => page(...batch, picture(), picture())).toThrow("preview_office_layout_invalid");
});

const item = (t: string, a: N["a"] = {}): N => ({ k: "item", a, c: [{ k: "t", t }] });
function show(type: string, c: N[], dir?: string) {
  const node = page({ k: "diagram", a: dir ? { type, dir } : { type }, c }).c![0];
  act(() =>
    root.render(
      <Diagram node={node} width={480} height={320} shape={(_, i) => <span key={i}>saved {i}</span>} />
    )
  );
  return host.querySelector<HTMLElement>("[data-diagram]")!;
}
it("prefers explicit drawings and keeps unrecognized or cyclic diagrams readable", () => {
  expect(show("organization", [{ k: "sp" }, { k: "cxnSp" }]).textContent).toBe("saved 0saved 1");
  expect(show("unknown", [item("A")]).dataset.diagram).toBe("structure");
  const cyclic = show("organization", [item("A"), item("B", { parent: "2" }), item("C", { parent: "1" })]);
  expect(cyclic.dataset.diagram).toBe("structure");
  expect(cyclic.textContent).toContain("C");
});

it("reserves a whole hanging branch before laying out an adjacent subtree", () => {
  const values = [item("A"), item("B", { dir: "r" }), item("C"), item("D"), item("E"), item("F")];
  const { points, edges } = smartTree(values, [0], [[1, 2], [3, 4], [5], [], [], []], false);
  expect(points[3].x).toBe(points[4].x);
  expect(points[4].y).toBeGreaterThan(points[3].y);
  expect(points[5].x - points[4].x).toBeGreaterThanOrEqual(0.99);
  expect(edges.filter((e) => e.side)).toHaveLength(2);
});

it("mirrors a process in document order and keeps all its chevrons in the graphic", () => {
  const values = [item("Last", { idx: "1" }), item("First", { idx: "0" })];
  const x = (id: number) =>
    parseFloat(host.querySelector<HTMLElement>('[data-smart-label="' + id + '"]')!.parentElement!.style.left);
  expect(show("chevron", values).dataset.diagram).toBe("template");
  expect(x(1)).toBeLessThan(x(0));
  expect(show("chevron", values, "rev").getAttribute("aria-label")).toContain("First · Last");
  expect(x(1)).toBeGreaterThan(x(0));
  host.querySelectorAll<HTMLElement>(".zc-smart-frame").forEach(({ style }) => {
    expect(parseFloat(style.left)).toBeGreaterThanOrEqual(-0.001);
    expect(parseFloat(style.left) + parseFloat(style.width)).toBeLessThanOrEqual(480.001);
  });
});

it("places the third quadrant on the lower right and fits all child paragraphs", () => {
  const list = Array.from({ length: 20 }, (_, i) => item("Detail " + i, { parent: "2" }));
  const matrix = show("matrix", [item("A"), item("B"), item("C"), item("D"), ...list]);
  const frame = (id: number) =>
    matrix.querySelector<HTMLElement>('[data-smart-label="' + id + '"]')!.parentElement!;
  expect(parseFloat(frame(2).style.left)).toBeGreaterThan(parseFloat(frame(3).style.left));
  expect(parseFloat(frame(2).style.top)).toBeGreaterThan(parseFloat(frame(1).style.top));
  expect(frame(4).textContent).toContain("Detail 19");
  expect(parseFloat(frame(4).style.fontSize) * 20 * 1.12).toBeLessThanOrEqual(
    parseFloat(frame(4).style.height)
  );
});

it("separates the assistant from the manager's direct reports in a multi-root chart", () => {
  const items = [
    item("Manager"),
    item("First"),
    item("Second"),
    item("Manager 2"),
    item("Assistant", { type: "assistant" }),
  ];
  const { points } = smartTree(items, [0, 3], [[1, 2, 4], [], [], [], []], false);
  expect(points[4].x).toBeLessThan(points[0].x - 0.4);
  expect(points[4].y).toBeLessThan(points[1].y);
  expect(points[1].y).toBe(points[2].y);
});

it("keeps detail paragraphs with their topics instead of adding steps", () => {
  const diagram = show("arrowList", [
    item("A"),
    item("First", { parent: "0" }),
    item("Second", { parent: "0" }),
    item("B"),
    item("Third", { parent: "3" }),
  ]);
  expect(diagram.querySelectorAll("[data-smart-label]")).toHaveLength(4);
  expect(diagram.querySelector('[data-smart-label="1"]')?.textContent).toBe("• First\n• Second");
  expect(diagram.querySelector('[data-smart-label="4"]')?.textContent).toBe("• Third");
});

it("strokes an open custom outline along its interior instead of clipping the bounding box border", () => {
  const item = page({
    k: "sp",
    c: [{ k: "spPr", c: [
      { k: "xfrm", c: [{ k: "off", a: { x: "0", y: "0" } }, { k: "ext", a: { cx: "952500", cy: "476250" } }] },
      { k: "custGeom", c: [{ k: "path", a: { w: "100", h: "50" }, t: "M 0 25 Q 50 0 100 25 L 50 50" }] },
      { k: "noFill" },
      { k: "ln", a: { w: "19050" }, c: [{ k: "solidFill", c: [{ k: "srgbClr", a: { val: "0078D7" } }] }] },
    ] }],
  });
  act(() => root.render(<Slide page={item} styles={[]} fallback={null} />));
  const curve = host.querySelector("svg.zc-slide-item path");
  expect(curve?.getAttribute("d")).toBe("M 0.00 25.00 Q 50.00 0.00 100.00 25.00 L 50.00 50.00");
  expect(curve?.getAttribute("stroke")?.toLowerCase()).toBe("#0078d7");
  expect(curve?.getAttribute("stroke-width")).toBe("2");
  expect(curve?.getAttribute("fill")).toBe("none");
});
