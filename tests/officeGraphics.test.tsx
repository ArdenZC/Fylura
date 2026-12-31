// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, it, expect } from "vitest";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import type { OfficeNode as N } from "../src/types/fileWorkspace";
import { OfficeChart } from "../src/views/fileLibrary/preview/office/OfficeChart";
import { Slide } from "../src/views/fileLibrary/preview/office/Slide";
import { chartData, stackSeries, valueScale } from "../src/views/fileLibrary/preview/office/chartModel";
import { shapePath, gradient } from "../src/views/fileLibrary/preview/office/DrawingGeometry";
import { officeColors } from "../src/views/fileLibrary/preview/office/officeColors";
import { Sheet } from "../src/views/fileLibrary/preview/office/Sheet";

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
});
const n = (k: string, a?: N["a"], c?: N[]): N => ({ k, a, c });
const title = (t: string): N => ({ k: "t", t });
const points = (k: string, xs: (string | number | null)[]) =>
  n(
    k,
    {},
    xs.flatMap((x, i) => (x === null ? [] : [{ k: "t", a: { idx: String(i) }, t: String(x) }]))
  );
const series = (name: string, data: (number | null)[], other: N[] = []) =>
  n("series", {}, [
    title(name),
    points("categories", ["Jan", "Feb", "Mar"]),
    points("values", data),
    ...other,
  ]);
function page(blocks: N[]) {
  return parseOfficeLayout({ pages: [{ k: "", c: blocks }], styles: [], incomplete: false }).pages[0];
}
function showChart(chart: N) {
  const data = page([chart]).c![0];
  act(() => root.render(<OfficeChart node={data} theme={[]} width={490} height={320} />));
}
const base = n("plot", { type: "bar", grouping: "stacked", id: "2" }, [
  series("North", [23, -42, 70]),
  series("South", [5, 12, 11]),
]);
const combo = n("chart", { legend: "b" }, [
  title("Monthly"),
  base,
  n("plot", { type: "line", id: "4" }, [series("Rate", [0.7, 0.88, 1])]),
  n("axis", { id: "2", min: "-50", max: "100" }),
  n("axis", { id: "4", min: "0.7", max: "1", formatCode: "0%" }),
]);

it("uses independent scales for a stacked column and percentage line chart at the worksheet anchor", () => {
  const data = chartData(combo, [], "Series");
  expect(data.series.map((s) => s.axis?.a?.id)).toEqual(["2", "2", "4"]);
  expect(stackSeries(data.series)[1].points.map((p) => [p.bottom, p.top])).toEqual([
    [23, 28],
    [0, 12],
    [70, 81],
  ]);
  const sheet = page([
    n("drawing", {}, [
      n("twoCellAnchor", {}, [
        n("from", {}, [
          { k: "row", t: "1" },
          { k: "col", t: "1" },
        ]),
        n("to", {}, [
          { k: "row", t: "14" },
          { k: "col", t: "7" },
        ]),
        n("graphicFrame", {}, [combo]),
      ]),
    ]),
  ]);
  act(() => root.render(<Sheet page={sheet} styles={[]} lines={["A1\tTest"]} fallback="Fallback" />));
  expect(host.querySelectorAll("[data-chart-axis]")).toHaveLength(2);
  expect(host.querySelectorAll('[data-chart-series="bar"] rect')).toHaveLength(6);
  expect(host.querySelectorAll('[data-chart-series="line"] circle')).toHaveLength(3);
  expect(host.querySelector('[data-chart-axis="1"]')?.textContent).toContain("100%");
  expect(host.querySelector('[role="img"]')?.getAttribute("aria-label")).toBe("Monthly");
  expect(host.textContent).toContain("Rate");
});
it("shows missing line points as gaps, connecting or zeroing them only when the producer requests it", () => {
  const plot = n("plot", { type: "line" }, [series("Orders", [2, 5, null, 8, 6])]);
  showChart(n("chart", {}, [plot]));
  expect(host.querySelectorAll("g[data-chart-series] path")).toHaveLength(2);
  showChart(n("chart", { state: "span" }, [plot]));
  expect(host.querySelectorAll("g[data-chart-series] path")).toHaveLength(1);
  const zero = n("chart", { state: "zero" }, [n("plot", { type: "line" }, [series("Orders", [3, null, 4])])]);
  expect(chartData(zero, [], "Series").series[0].points.map((p) => p.value)).toEqual([3, 0, 4]);
});
it("respects explicit limits, descending axes and signed and percent stacks", () => {
  const scale = valueScale([0.76, 0.91], n("axis", { min: "0.7", max: "1", dir: "maxMin" }));
  expect(scale.ticks).toEqual([0.7, 0.75, 0.8, 0.85, 0.9, 0.95, 1]);
  expect(scale.ratio(1)).toBe(0);
  expect(scale.ratio(0.7)).toBe(1);
  const group = n("plot", { type: "bar", grouping: "percentStacked" }, [
    series("A", [3, 0]),
    series("B", [1, 0]),
  ]);
  const stacks = stackSeries(chartData(n("chart", {}, [group]), [], "Series").series);
  expect(stacks[1].points.map((p) => p.top)).toEqual([1, 0]);
  expect(stacks[0].points[0].amount).toBe(0.75);
  const area = n("plot", { type: "area", grouping: "stacked" }, base.c);
  const areaPoints = stackSeries(chartData(n("chart", {}, [area]), [], "Series").series);
  expect(areaPoints[1].points[1].bottom).toBe(-42);
});
it("draws per-slice colors, percentages, single-slice arcs and a numeric scatter axis", () => {
  const ring = n("plot", { type: "doughnut", labels: "showPercent", sz: "55" }, [series("Share", [3, 1])]);
  showChart(n("chart", { legend: "r" }, [ring]));
  expect(host.querySelectorAll("path")).toHaveLength(2);
  expect(host.querySelector("path")?.getAttribute("fill")).not.toBe(
    host.querySelectorAll("path")[1].getAttribute("fill")
  );
  expect(host.textContent).toContain("75%");
  showChart(n("chart", {}, [n("plot", { type: "pie" }, [series("Only", [10])])]));
  expect(host.querySelector("path")?.getAttribute("d")).toContain(" A ");
  const scatter = n("plot", { type: "scatter" }, [
    series("Cloud", [2, 3, 9], [points("coordinates", [1, 2, 21])]),
  ]);
  showChart(n("chart", {}, [scatter]));
  const x = Array.from(host.querySelectorAll("circle"), (el) => Number(el.getAttribute("cx")));
  expect(x[2] - x[1]).toBeGreaterThan(10 * (x[1] - x[0]));
  expect(host.innerHTML).not.toMatch(/Infinity|NaN/);
});
it("bounds malformed data and never accepts chart formulas or relationship targets over the wire", () => {
  expect(() => page([n("chart", { Target: "bad" })])).toThrow();
  expect(() => page([n("chart", {}, [n("f")])])).toThrow();
  expect(() => page([n("diagram", { modelId: "private" })])).toThrow();
  showChart(
    n("chart", {}, [
      n("plot", { type: "line" }, [
        n("series", {}, [n("values", {}, [{ k: "t", t: "NaN", a: { idx: "987654321" } }])]),
      ]),
    ])
  );
  expect(host.querySelector("svg")).toBeNull();
  expect(host.querySelector(".zc-office-unavailable")).not.toBeNull();
});
const transform = n("xfrm", {}, [n("off", { x: "0", y: "0" }), n("ext", { cx: "5715000", cy: "3048000" })]);
function showSlide(children: N[]) {
  const doc = page(children);
  act(() => root.render(<Slide page={doc} styles={[]} fallback="Fallback" />));
}
it("projects SmartArt geometry or its actual parent edges and does not recurse on cycles", () => {
  const diagram = (children: N[]) => n("graphicFrame", {}, [transform, n("diagram", {}, children)]);
  const item = (name: string, parent?: string) => n("item", parent ? { parent } : {}, [title(name)]);
  showSlide([diagram([item("Lead"), item("Editor", "0"), item("Reviewer", "0")])]);
  expect(host.querySelectorAll('[data-diagram="structure"] path')).toHaveLength(2);
  expect(host.textContent).toContain("Lead");
  showSlide([diagram([item("Left", "1"), item("Right", "0")])]);
  expect(host.querySelectorAll("svg rect")).toHaveLength(2);
  const cached = n("sp", {}, [
    n("spPr", {}, [transform, n("prstGeom", { prst: "chevron" })]),
    n("txBody", {}, [n("p", {}, [title("Review")])]),
  ]);
  showSlide([diagram([cached]), n("graphicFrame", {}, [transform, combo])]);
  expect(host.querySelector('[data-diagram="saved"]')?.textContent).toBe("Review");
  expect(host.querySelector(".zc-office-chart")).not.toBeNull();
});
it("preserves vertical text, auto-numbering, baseline offsets, connector arrows and safe geometry", () => {
  const run = n("r", {}, [n("rPr", { baseline: "30000", sz: "1600" }), title("2")]);
  const p = n("p", {}, [n("pPr", {}, [n("buAutoNum", { type: "arabicPeriod", startAt: "3" })]), run]);
  showSlide([
    n("sp", {}, [n("spPr", {}, [transform]), n("txBody", {}, [n("bodyPr", { vert: "eaVert" }), p, p])]),
    n("cxnSp", {}, [n("spPr", {}, [transform, n("ln", {}, [n("tailEnd", { type: "triangle" })])])]),
  ]);
  expect(host.querySelector<HTMLElement>(".zc-slide-text")?.style.writingMode).toBe("vertical-rl");
  expect(Array.from(host.querySelectorAll(".zc-slide-bullet"), (e) => e.textContent)).toEqual(["3.", "4."]);
  expect(host.querySelector<HTMLElement>("p span:last-child")?.style.verticalAlign).toMatch(/em$/);
  expect(host.querySelector("[marker-end]")).not.toBeNull();
  const line = (x: string) =>
    n("spPr", {}, [
      n("custGeom", {}, [
        n("path", { w: "100", h: "100" }, [n("moveTo", {}, [n("pt", { x, y: "50" })]), n("close")]),
      ]),
    ]);
  expect(shapePath(line("25"), 200, 100)).toContain("50.00 50.00");
  expect(shapePath(line("gd1"), 200, 100)).toBeUndefined();
  const fill = n("spPr", {}, [
    n("gradFill", {}, [
      n("gs", { pos: "0" }, [n("srgbClr", { val: "112233" })]),
      n("gs", { pos: "100000" }, [n("srgbClr", { val: "334455" })]),
    ]),
  ]);
  expect(gradient(fill, officeColors([]).drawing)).toBe("linear-gradient(90deg, #112233 0%, #334455 100%)");
});

it("projects 3D bar faces into depth layers while retaining signed and normalized stacks", () => {
  const plot = n("plot", { type: "bar3D", grouping: "standard", gapDepth: "120" }, base.c);
  const show = (rotY: string) =>
    showChart(n("chart", { rotX: "18", rotY, perspective: "35", depthPercent: "110" }, [plot]));
  show("30");
  const face = () => host.querySelector("[data-depth-faces] path")?.getAttribute("d");
  expect(host.querySelector("[data-chart-depth]")?.getAttribute("data-chart-depth")).toBe("2");
  expect(host.querySelectorAll("[data-depth-faces] path")).toHaveLength(18);
  const first = face();
  show("330");
  expect(first).toBeTruthy();
  expect(face()).not.toBe(first);
  const stacked = n("chart", { rAngAx: "1" }, [
    n("plot", { type: "bar3D", grouping: "percentStacked", dir: "bar" }, base.c),
  ]);
  showChart(stacked);
  expect(host.querySelector("[data-chart-depth]")?.getAttribute("data-chart-depth")).toBe("1");
  expect(host.textContent).toContain("100%");
  const stack = stackSeries(chartData(stacked, [], "").series);
  expect(stack[1].points[1].bottom).toBe(0);
  expect(stack[1].points[0].top).toBeCloseTo(1);
});
it("draws 3D lines and area gaps, exploded pies, wireframes and surface contours without invalid geometry", () => {
  for (const type of ["area3D", "line3D"]) {
    showChart(
      n("chart", { rotX: "NaN", rotY: "9999" }, [n("plot", { type }, [series("Data", [2, null, 5])])])
    );
    expect(host.querySelectorAll("[data-depth-faces] path")).toHaveLength(0);
    showChart(n("chart", { state: "span" }, [n("plot", { type }, [series("Data", [2, null, 5])])]));
    expect(host.querySelectorAll("[data-depth-faces] path").length).toBeGreaterThan(1);
  }
  const pie = series("Share", [3, 1]);
  pie.a = { explosion: "25" };
  showChart(
    n("chart", { rotX: "30", rotY: "80" }, [n("plot", { type: "pie3D", labels: "showPercent" }, [pie])])
  );
  expect(host.textContent).toContain("75%");
  expect(host.querySelectorAll('[data-chart-series="pie"] > path')).toHaveLength(2);
  const grid = [series("North", [1, 14, 30]), series("South", [21, 4, 3])];
  for (const type of ["surface", "surface3D"]) {
    showChart(n("chart", { legend: "b" }, [n("plot", { type, wireframe: "1" }, grid)]));
    const edges = host.querySelectorAll("[data-depth-faces] path");
    expect(edges.length).toBeGreaterThan(2);
    expect([...edges].every((p) => p.getAttribute("fill") === "none")).toBe(true);
    expect(new Set([...edges].map((n) => n.getAttribute("stroke"))).size).toBeGreaterThan(1);
    showChart(n("chart", {}, [n("plot", { type }, grid)]));
    expect(host.querySelector("[data-depth-faces] path")?.getAttribute("fill")).not.toBe("none");
    expect(host.innerHTML).not.toMatch(/Infinity|NaN/);
  }
});
it("preserves absolute chart anchors in chart-only sheets", () => {
  const doc = page([
    n("drawing", {}, [
      n("absoluteAnchor", {}, [
        n("pos", { x: "0", y: "0" }),
        n("ext", { cx: "3810000", cy: "1905000" }),
        n("graphicFrame", {}, [combo]),
      ]),
    ]),
  ]);
  act(() => root.render(<Sheet page={doc} styles={[]} lines={[]} fallback="Fallback" />));
  expect(host.querySelector(".zc-office-chart")?.getAttribute("viewBox")).toBe("0 0 400 200");
});
it("converts nested group coordinates before rounding to pixels", () => {
  const group = n("grpSp", {}, [
    n("grpSpPr", {}, [
      n("xfrm", {}, [
        n("off", { x: "0", y: "0" }),
        n("ext", { cx: "1905000", cy: "952500" }),
        n("chOff", { x: "400", y: "600" }),
        n("chExt", { cx: "2000", cy: "1000" }),
      ]),
    ]),
    n("sp", {}, [
      n("spPr", {}, [
        n("xfrm", {}, [n("off", { x: "900", y: "700" }), n("ext", { cx: "600", cy: "300" })]),
        n("prstGeom", { prst: "ellipse" }),
      ]),
    ]),
  ]);
  showSlide([group]);
  const child = host.querySelector<HTMLElement>(".zc-slide-item > .zc-slide-item");
  expect(child?.style.left).toBe("50px");
  expect(child?.style.top).toBe("10px");
  expect(child?.style.width).toBe("60px");
  expect(child?.style.height).toBe("30px");
});
it("layers inherited art under foreground content, honors suppression and preserves light text in a dark scheme", () => {
  const art = n("sp", {}, [n("spPr", {}, [transform, n("prstGeom", { prst: "ellipse" })])]);
  const placeholder = n("sp", {}, [
    n("ph", { type: "title" }),
    n("txBody", {}, [n("p", {}, [title("Sample")])]),
  ]);
  const bg = n("bg", {}, [n("bgPr", {}, [n("solidFill", {}, [n("schemeClr", { val: "bg1" })])])]);
  const m = n("master", {}, [
    n("mapColor", { type: "bg1", val: "dk1" }),
    n("mapColor", { type: "tx1", val: "lt1" }),
    art,
    placeholder,
    bg,
  ]);
  const body = n("txBody", {}, [
    n("p", {}, [n("pPr", {}, [n("buChar", { char: "\u009e" })]), title("Actual")]),
  ]);
  const fg = n("sp", { useBgFill: "1" }, [
    n("spPr", {}, [transform]),
    n("style", {}, [n("fillRef", { idx: "1" }, [n("schemeClr", { val: "accent1" })])]),
    body,
  ]);
  const layout = n("layout", {}, [m, art]);
  showSlide([layout, fg]);
  expect(host.querySelectorAll(".zc-slide-item")).toHaveLength(3);
  expect(host.querySelector<HTMLElement>(".zc-slide-text")?.style.backgroundColor).toBe("");
  expect(host.textContent).toContain("•Actual");
  expect(host.textContent).not.toContain("Sample");
  const slide = host.querySelector<HTMLElement>(".zc-layout-slide")!;
  expect(slide.style.color).toMatch(/(#ffffff|255,\s*255,\s*255)/i);
  expect(slide.style.backgroundColor).toMatch(/(#000000|0,\s*0,\s*0)/i);
  showSlide([layout, n("hideMaster"), fg]);
  expect(host.querySelectorAll(".zc-slide-item")).toHaveLength(2);
  expect(() => page([n("blip", { slot: "0" })])).toThrow();
});

it("keeps slide text ink, suppresses invisible backing labels and omits empty bullets", () => {
  const fill = (end: string) => n("gradFill", {}, [
    n("gs", { pos: "0" }, [n("srgbClr", { val: "112233" })]),
    n("gs", { pos: "100000" }, [n("srgbClr", { val: end })]),
  ]);
  const run = (text: string, ink: N) => n("r", {}, [n("rPr", {}, [ink]), title(text)]);
  const bullet = n("pPr", {}, [n("buChar", { char: "•" })]);
  showSlide([
    n("sp", {}, [
      n("spPr", {}, [transform]),
      n("txBody", {}, [
        n("bodyPr", {}, [n("normAutofit")]),
        n("p", {}, [bullet, run("1", n("noFill"))]),
        n("p", {}, [bullet, run("Cloud", fill("112233")), run("AI", fill("556677"))]),
        n("p", {}, [bullet]),
      ]),
    ]),
    n("sp", {}, [n("spPr", {}, [transform, n("prstGeom", { prst: "plus" })])]),
  ]);
  expect(host.querySelector('[data-slide-fit="auto"]')?.textContent).toBe("•CloudAI");
  expect(host.querySelectorAll(".zc-slide-gradient-text")).toHaveLength(1);
  expect(host.querySelector(".zc-slide-gradient-text")?.textContent).toBe("AI");
  expect(host.querySelector<HTMLElement>(".zc-slide-bullet + span")?.style.color).toBe("#112233");
  expect(host.querySelector<HTMLElement>(".zc-slide-item:last-child")?.style.clipPath).toContain("37.5%");
});
