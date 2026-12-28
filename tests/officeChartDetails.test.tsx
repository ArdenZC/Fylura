// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, expect, it } from "vitest";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import type { OfficeNode as N } from "../src/types/fileWorkspace";
import { OfficeChart } from "../src/views/fileLibrary/preview/office/OfficeChart";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
const host = document.createElement("div");
const root = createRoot(host);
afterAll(() => {
  act(() => root.unmount());
});

const n = (k: string, a: N["a"] = {}, c?: N[]): N => ({ k, a, c });
const values = (first?: string) =>
  n("values", {}, [
    { k: "t", t: "1", a: { idx: "0", ...(first ? { explosion: first } : {}) } },
    { k: "t", t: "1", a: { idx: "1" } },
  ]);
const series = (a: N["a"] = {}, c: N[] = []) => n("series", a, [values(), ...c]);
function show(...plots: N[]) {
  const page = n("", {}, [n("chart", {}, plots)]);
  const node = parseOfficeLayout({ pages: [page], styles: [], incomplete: false }).pages[0].c![0];
  act(() => root.render(<OfficeChart node={node} theme={[]} width={500} height={325} />));
  expect(host.innerHTML).not.toMatch(/Infinity|NaN/);
}

it("moves exploded slices with their labels, reserving space for the largest displacement", () => {
  show(n("plot", { type: "pie", labels: "showPercent" }, [n("series", {}, [values("28")])]));
  const slices = host.querySelectorAll('[data-chart-series="pie"] > g');
  const value = (el: Element) => Number(el.getAttribute("transform")?.split(/[ (]/)[1]);
  // (325 - 3 - 10) / 2 - 6 = 150 pixels available.
  expect(value(slices[0])).toBeCloseTo((150 * 0.28) / 1.28);
  expect(slices[0].querySelector("text")?.textContent).toBe("50%");
  expect(slices[1].hasAttribute("transform")).toBe(false);

  show(n("plot", { type: "pie" }, [series({ explosion: "25" })]));
  const all = host.querySelectorAll('[data-chart-series="pie"] > g');
  expect(value(all[0])).toBeCloseTo(30);
  expect(value(all[1])).toBeCloseTo(-30);
  show(n("plot", { type: "doughnut" }, [n("series", { explosion: "25" }, [values("0")])]));
  expect(host.querySelectorAll('[data-chart-series="doughnut"] > g[transform]')).toHaveLength(1);
});

it("respects per-series marker suppression, line width and explicit shape over group defaults", () => {
  show(n("plot", { type: "line", marker: "1" }, [series({ marker: "none", w: "28575" })]));
  expect(host.querySelectorAll("circle")).toHaveLength(0);
  expect(host.querySelector("path")?.getAttribute("stroke-width")).toBe("3");
  show(n("plot", { type: "line", marker: "0" }, [series({ marker: "diamond", sz: "9" })]));
  expect(host.querySelector('rect[transform^="rotate"]')?.getAttribute("width")).toBe("12");
});

it("retains the gradient rather than a black outline and measures cluster gaps in bar widths", () => {
  const gradient = n("gradFill", {}, [
    n("gs", { pos: "0" }, [n("srgbClr", { val: "8599D3" })]),
    n("gs", { pos: "100000" }, [n("srgbClr", { val: "5876AE" })]),
    n("lin", { ang: "0" }),
  ]);
  show(n("plot", { type: "bar", gap: "150", overlap: "50" }, [series({}, [gradient]), series()]));
  const bars = host.querySelectorAll('[data-chart-series="bar"] rect');
  const dx = (i: number) => Number(bars[i].getAttribute("x")) - Number(bars[0].getAttribute("x"));
  const width = Number(bars[0].getAttribute("width"));
  expect(dx(1)).toBeCloseTo(width * 3);
  expect(dx(2)).toBeCloseTo(width / 2);
  const stops = host.querySelectorAll("stop");
  expect(Array.from(stops, (s) => s.getAttribute("stop-color"))).toEqual(["#8599D3", "#5876AE"]);
  expect(bars[0].getAttribute("fill")).toBe("url(#" + stops[0].parentElement?.id + ")");
});

it("places mid-category area endpoints on the edge ticks without extra marker dots", () => {
  show(n("axis", { id: "v", anchor: "midCat" }), n("plot", { type: "area", id: "v" }, [series()]));
  expect(host.querySelector("path")?.getAttribute("d")).toMatch(/^M0 /);
  expect(
    Array.from(host.querySelectorAll("svg > g > g > text"), (t) => t.getAttribute("text-anchor"))
  ).toEqual(["start", "end"]);
  expect(host.querySelectorAll("circle")).toHaveLength(0);
});

it("binds combo axes by their saved side even when the right-axis bar series comes first", () => {
  show(
    n("plot", { type: "bar", id: "R" }, [series()]),
    n("plot", { type: "line", id: "L" }, [series()]),
    n("axis", { id: "L", pos: "l", min: "0", max: "50" }),
    n("axis", { id: "R", pos: "r", min: "0", max: "10" })
  );
  expect(host.querySelector('[data-chart-axis="0"]')?.lastElementChild?.textContent).toBe("50");
  expect(host.querySelector('[data-chart-axis="1"]')?.lastElementChild?.textContent).toBe("10");
  const bar = host.querySelector('[data-chart-series="bar"] rect')!;
  const line = host.querySelector('[data-chart-series="line"] circle')!;
  expect(Number(bar.getAttribute("y"))).toBeLessThan(Number(line.getAttribute("cy")));
});

const bubbleSeries = (ys: [string, string][], xs?: (string | null)[]) =>
  n("series", {}, [
    n(
      "values",
      {},
      ys.map(([t, sz], i) => ({ k: "t", t, a: { idx: String(i), sz } }))
    ),
    ...(xs
      ? [
          n(
            "coordinates",
            {},
            xs.flatMap((t, i) => (t === null ? [] : [{ k: "t", t, a: { idx: String(i) } }]))
          ),
        ]
      : []),
  ]);

const bubbles = () =>
  Array.from(host.querySelectorAll('[data-chart-series="bubble"] circle'), (el) => ({
    x: Number(el.getAttribute("cx")),
    y: Number(el.getAttribute("cy")),
    radius: Number(el.getAttribute("r")),
  }));

it("uses a common area scale for bubbles and preserves zero Y with omitted X series", () => {
  // The Office sample has three one-point series. Each has its own first ordinal X.
  const series = [bubbleSeries([["0", "1"]]), bubbleSeries([["2", "3"]]), bubbleSeries([["4", "1"]])];
  show(n("plot", { type: "bubble", sz: "100" }, series));
  const [low, middle, high] = bubbles();
  expect(bubbles()).toHaveLength(3);
  expect(low.x).toBe(middle.x);
  expect(high.x).toBe(middle.x);
  expect(low.y - middle.y).toBeCloseTo(middle.y - high.y);
  expect(low.y).toBeGreaterThan(high.y);
  expect(high.y).toBeGreaterThanOrEqual(high.radius);
  expect((middle.radius / low.radius) ** 2).toBeCloseTo(3);
  expect(host.querySelector('[data-chart-series="bubble"] path')).toBeNull();
  show(n("plot", { type: "bubble", sz: "50" }, series));
  expect(bubbles()[1].radius).toBeCloseTo(middle.radius / 2);
});

it("keeps numeric X spacing, skips invalid sizes and does not invent values for sparse X caches", () => {
  const items = bubbleSeries(
    [
      ["3", "2"],
      ["4", "1"],
      ["6", "9"],
      ["5", "2"],
      ["8", "0"],
      ["1", "-3"],
      ["6", "NaN"],
      ["1", "Infinity"],
    ],
    ["3", "5", null, "15", "16", "17", "18", "19"]
  );
  show(n("plot", { type: "bubble", labels: "showBubbleSize" }, [items]));
  const points = bubbles();
  expect(points).toHaveLength(3);
  expect(points[2].x - points[1].x).toBeCloseTo((points[1].x - points[0].x) * 5);
  expect(host.querySelector('[data-chart-series="bubble"] text')?.textContent).toBe("2");
  expect(host.querySelector('[data-chart-series="bubble"] circle title')?.textContent).toContain("3 · 3 · 2");
  show(n("plot", { type: "bubble" }, [bubbleSeries([["1", "2"]], [])]));
  expect(bubbles()).toHaveLength(0);
});

it("reserves label room for signed Excel rotations and leaves automatic angles horizontal", () => {
  const category = n("categories", {}, [
    { k: "t", t: "Column1", a: { idx: "0" } },
    { k: "t", t: "Column2", a: { idx: "1" } },
  ]);
  const render = (rot: string) => {
    show(
      n("axis", { id: "X", rot }, [{ k: "t", t: "Category" }]),
      n("plot", { type: "bar", x: "X" }, [series({}, [category])])
    );
    return Number(host.querySelector('[data-chart-series="bar"] rect')?.getAttribute("height"));
  };
  const full = render("-60000000");
  expect(host.querySelector("text[transform]")).toBeNull();
  const tilted = render("2700000");
  const first = host.querySelector('text[transform$="rotate(45)"]');
  expect(first?.textContent).toBe("Column1");
  expect(first?.getAttribute("text-anchor")).toBe("start");
  expect(tilted).toBeLessThan(full);
  expect(render("-5400000")).toBeLessThan(tilted);
  expect(host.querySelector('text[transform$="rotate(-90)"]')?.getAttribute("text-anchor")).toBe("end");
  expect(host.textContent).toContain("Category");
});

it("keeps category titles on the side of horizontal bars and value titles below", () => {
  show(
    n("axis", { id: "X" }, [{ k: "t", t: "Month" }]),
    n("axis", { id: "Y" }, [{ k: "t", t: "Sales" }]),
    n("plot", { type: "bar", x: "X", id: "Y", dir: "bar" }, [series()])
  );
  expect(host.querySelector('text[transform$="rotate(-90)"]')?.textContent).toBe("Month");
  expect(host.textContent).toContain("Sales");
});

it("respects the scatter series hidden line and independent green marker with no outline", () => {
  const hidden = n("ln", {}, [n("noFill")]);
  const style = n("spPr", {}, [n("solidFill", {}, [n("srgbClr", { val: "92D050" })]), hidden]);
  const coordinates = n("coordinates", {}, [
    { k: "t", t: "1", a: { idx: "0" } },
    { k: "t", t: "2", a: { idx: "1" } },
  ]);
  show(
    n("plot", { type: "scatter", dir: "lineMarker" }, [
      series({ marker: "circle", w: "19050" }, [hidden, style, coordinates]),
    ])
  );
  expect(host.querySelector('[data-chart-series="scatter"] path')).toBeNull();
  expect(host.querySelectorAll('circle[fill="#92D050"][stroke="none"]')).toHaveLength(2);
  show(n("plot", { type: "line" }, [series({}, [style])]));
  expect(host.querySelector("path")?.getAttribute("stroke")).toBe("#4472C4");

  const themed = n("spPr", {}, [
    n("noFill"),
    n("ln", { w: "19050" }, [n("solidFill", {}, [n("schemeClr", { val: "accent2" })])]),
  ]);
  show(n("plot", { type: "line" }, [series({}, [themed])]));
  expect(host.querySelectorAll('circle[fill="none"][stroke="#ED7D31"][stroke-width="2"]')).toHaveLength(2);
});

it("uses radar styles for outline, markers and fill", () => {
  const render = (dir: string) => {
    show(n("plot", { type: "radar", dir }, [series()]));
    return host.querySelector('[data-chart-series="radar"]')!;
  };
  expect(render("standard").querySelector("polygon")?.getAttribute("fill")).toBe("none");
  expect(render("marker").querySelectorAll("circle")).toHaveLength(2);
  expect(render("filled").querySelector("polygon")?.getAttribute("fill")).toBe("#4472C4");
  expect(host.querySelectorAll("circle")).toHaveLength(0);
});

it("keeps descriptive chart metadata without plotting any hidden source values", () => {
  const page = n("", {}, [
    n("chart", { state: "hiddenSource" }, [
      n("axis", { type: "catAx" }, [{ k: "t", t: "Year" }]),
      n("axis", { type: "valAx" }, [{ k: "t", t: "Revenue" }]),
      n("plot", { type: "line", sz: "5" }),
    ]),
  ]);
  const node = parseOfficeLayout({ pages: [page], styles: [], incomplete: true }).pages[0].c![0];
  act(() => root.render(<OfficeChart node={node} theme={[]} width={500} height={325} />));
  const detail = host.querySelector("[data-chart-hidden]");
  expect(detail?.textContent).toContain("Year · Revenue");
  expect(detail?.textContent).toContain("Line chart · Series · 5");
  expect(detail?.textContent).toContain("Preview skips hidden worksheets");
  expect(host.querySelector("svg")).toBeNull();
  show();
  expect(host.querySelector("[data-chart-hidden]")).toBeNull();
  expect(host.textContent).toContain("Chart data is unavailable");
});

it("plots projected clustered columns around zero in source order", () => {
  const points = ["2", "5", "4", "6", "-5", "-6", "-4", "7", "8", "6", "7", "5"];
  show(n("plot", { type: "bar", dir: "col", grouping: "clustered", labels: "showVal" }, [
    n("series", {}, [n("values", {}, points.map((t, i) => ({ k: "t", a: { idx: String(i) }, t })))]),
  ]));
  const bars = host.querySelectorAll('[data-chart-series="bar"] rect');
  expect(bars).toHaveLength(12);
  expect(Number(bars[0].getAttribute("y"))).toBeLessThan(Number(bars[4].getAttribute("y")));
  expect(bars[4].getAttribute("y")).toEqual(bars[6].getAttribute("y"));
  expect(host.querySelector("desc")?.textContent).toContain("5 -5, 6 -6, 7 -4");
});
