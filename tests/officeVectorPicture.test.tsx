// @vitest-environment happy-dom
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import type { OfficeNode } from "../src/types/fileWorkspace";
import { VectorPicture } from "../src/views/fileLibrary/preview/office/VectorPicture";

const stop = { k: "vectorStop", a: { color: "#123456", offset: "0.5", opacity: "0.35" } };
const ramp = { k: "vectorLinear", a: { x1: "2", x2: "8", y1: "3", y2: "7" }, c: [stop] };
const radial = { k: "vectorRadial", a: { cx: "5", cy: "5", r: "4" }, c: [stop] };
const path = {
  k: "vectorPath",
  a: { fill: "none", stroke: "none", width: "1", gradient: "0", opacity: "0.6" },
  t: "M5 7A3 2 0 0 1 1 7Z",
};
function checked(...c: OfficeNode[]) {
  const vector = { k: "vector", a: { x: "0", y: "0", w: "10", h: "10" }, c };
  const pages = [{ k: "", c: [{ k: "blip", c: [vector] }] }];
  return parseOfficeLayout({ pages, styles: [], incomplete: false }).pages[0].c![0].c![0];
}

it("gives repeated illustrations independent local paint definitions and preserves transparency", () => {
  const vector = checked(ramp, radial, path, { ...path, a: { ...path.a, gradient: "1" } });
  const html = renderToStaticMarkup(
    <>
      <VectorPicture vector={vector} style={{ opacity: 0.5 }} />
      <VectorPicture vector={vector} style={{ opacity: 0.5 }} />
    </>
  );
  const ids = Array.from(html.matchAll(/ id="([^"]+)"/g), (m) => m[1]);
  expect(new Set(ids).size).toBe(4);
  expect(Array.from(html.matchAll(/ fill="url\(#([^)]+)\)"/g), (m) => m[1])).toEqual(ids);
  expect(html).toContain("<radialGradient");
  expect(html).toContain("<linearGradient");
  expect(html).toContain('stop-opacity="0.35"');
  expect(html).toContain('opacity="0.6"');
  expect(html).toContain(path.t);
});

it("rejects malformed local paints, misplaced nodes, raw references and oversized gradients", () => {
  for (const bad of [
    [ramp, { ...path, a: { ...path.a, gradient: "1" } }],
    [ramp, { ...path, a: { ...path.a, gradient: "url(#other)" } }],
    [ramp, { ...path, a: { ...path.a, opacity: "1.2" } }],
    [{ ...ramp, a: { ...ramp.a, x1: "Infinity" } }, path],
    [{ ...ramp, a: { ...ramp.a, href: "https://example.invalid" } }, path],
    [{ ...ramp, c: [{ ...stop, a: { ...stop.a, color: "url(#other)" } }] }, path],
    [{ ...ramp, c: [{ ...stop, a: { ...stop.a, offset: "-0.1" } }] }, path],
    [{ ...ramp, c: Array(17).fill(stop) }, path],
    [...Array(17).fill(ramp), path],
    [{ ...radial, a: { ...radial.a, r: "0" } }, path],
    [ramp, path, radial],
    [stop, path],
    [ramp],
  ]) expect(() => checked(...bad)).toThrow("preview_office_layout_invalid");
});

it("supports bounded relative EMF cubics without permitting arbitrary SVG commands", () => {
  const curve = "M1000 1000c1 2 2 3 1 0c1 2 2 3 1 0Z";
  expect(checked(ramp, { ...path, t: curve }).c?.[1].t).toBe(curve);
  expect(() => checked(ramp, { ...path, t: curve.repeat(300) })).toThrow();
  expect(() => checked(ramp, { ...path, t: curve + "url(#external)" })).toThrow();
});
