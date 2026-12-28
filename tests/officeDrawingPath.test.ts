import { expect, it } from "vitest";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import type { OfficeNode as N } from "../src/types/fileWorkspace";
import { shapePath } from "../src/views/fileLibrary/preview/office/DrawingGeometry";

const geometry = (...paths: N[]): N => ({ k: "spPr", c: [{ k: "custGeom", c: paths }] });
const point = (x: string, y: string): N => ({ k: "pt", a: { x, y } });
const segment = (k: string, ...c: N[]): N => ({ k, c });
const bounds = { w: "100", h: "50" };
const path = (t: string): N => ({ k: "path", a: bounds, t });
const wire = (n: N) =>
  parseOfficeLayout({ pages: [{ k: "", c: [n] }], styles: [], incomplete: false }).pages[0].c![0];

it("reconstructs the same scaled line and Bézier shapes from compact and tree paths", () => {
  const compact = path("M -1 0 L 20 20 Q 30 30 50 40 C 75 45 80 50 90 40 Z");
  const tree: N = {
    k: "path",
    a: bounds,
    c: [
      segment("moveTo", point("-1", "0")),
      segment("lnTo", point("20", "20")),
      segment("quadBezTo", point("30", "30"), point("50", "40")),
      segment("cubicBezTo", point("75", "45"), point("80", "50"), point("90", "40")),
      segment("close"),
    ],
  };
  const rendered = shapePath(wire(geometry(compact)), 200, 150);
  expect(rendered).toBe(
    'path("M -2.00 0.00 L 40.00 60.00 Q 60.00 90.00 100.00 120.00 C 150.00 135.00 160.00 150.00 180.00 120.00 Z")'
  );
  expect(shapePath(wire(geometry(tree)), 200, 150)).toBe(rendered);
  expect(shapePath(wire(geometry(compact, tree)), 200, 150)).toContain("Z M -2.00");
  expect(shapePath(geometry({ k: "path", t: "M 9525 -9525" }), 10, 5)).toBe('path("M 1.00 -1.00")');
});

it("rejects raw geometry, malformed operands and ambiguous representations", () => {
  for (const text of [
    "", "M", "L 1 2", "M 1", "M 1 2 3", "M 0 0 Q 1 2 3", "M 0 0 C 1 2 3 4 5",
    "M 1 2 Z 0", "M 1  2", "M 1 2 ", "M 1\n2", "M +2 1", "M -0 1", "M 02 3",
    "M 1.5 0", "M 1e1 0", "M 0 NaN", "M 0 0 H 10", "M 0 0 a 1 2", 'M 0 0") url(x)',
    "M 1001 0", "M 0 -501", "M " + "1".repeat(32768),
  ]) {
    expect(shapePath(geometry(path(text)), 100, 50), text).toBeUndefined();
  }
  const mixed = { ...path("M 0 0"), c: [segment("moveTo", point("0", "0"))] };
  expect(shapePath(geometry(mixed), 100, 50)).toBeUndefined();
  expect(() => wire(geometry(mixed))).toThrow("preview_office_layout_invalid");
  expect(() => wire(path("M 0 0"))).toThrow("preview_office_layout_invalid");
  const wrong = { k: "path", c: [segment("moveTo", { k: "off", a: { x: "0", y: "0" } })] };
  expect(shapePath(geometry(wrong), 100, 50)).toBeUndefined();
  expect(shapePath(geometry(path("M 1 1")), Infinity, 50)).toBeUndefined();
  expect(shapePath(geometry({ ...path("M 0 0"), a: { w: "invalid" } }), 100, 50)).toBeUndefined();
});

it("applies one token budget across all subpaths including legacy point trees", () => {
  const many = path("M 0 0" + " L 1 1".repeat(999));
  const legacy = { k: "path", c: [segment("moveTo", point("0", "0"))] };
  expect(shapePath(geometry(many), 100, 50)).toBeTruthy();
  expect(shapePath(geometry(many, legacy), 100, 50)).toBeUndefined();
  expect(shapePath(geometry(legacy, many), 100, 50)).toBeUndefined();
  expect(shapePath(geometry(...Array(25).fill(legacy)), 100, 50)).toBeUndefined();
  expect(shapePath(geometry({ k: "path", t: "M -10000000001 0" }), 1e6, 20)).toBeUndefined();
});
