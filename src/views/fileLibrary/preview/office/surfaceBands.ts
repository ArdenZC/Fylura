import type { Point3 } from "./chartProjection";

type Band = { min: number; color: string };
const height = (p: Point3) => p[1];

function clip(points: Point3[], level: number, above: boolean, wire: boolean) {
  const out: Point3[] = [];
  let a = wire ? points[0] : points[points.length - 1];
  for (const b of points) {
    if (height(a) >= level !== height(b) >= level) {
      const t = (level - height(a)) / (height(b) - height(a));
      out.push([a[0] + t * (b[0] - a[0]), level, a[2] + t * (b[2] - a[2])]);
    }
    if (height(b) >= level === above) out.push(b);
    a = b;
  }
  return out;
}

// A surface legend describes value intervals, not data series. Clip two
// triangles at each contour height before projecting them into screen space.
// Wireframes use only the original grid edges, never the internal diagonal.
export function surfaceBands(
  cell: Point3[],
  bands: Band[],
  wire: boolean,
  path: (points: Point3[]) => string
) {
  const [a, b, c, d] = cell;
  const pieces = wire
    ? [
        [a, b],
        [b, c],
        [c, d],
        [d, a],
      ]
    : [
        [a, b, c],
        [a, c, d],
      ];
  const result = [];
  for (let i = 0; i < bands.length; i++) {
    let geometry = "";
    for (const piece of pieces) {
      let poly = i ? clip(piece, bands[i].min, true, wire) : piece;
      if (i + 1 < bands.length) poly = clip(poly, bands[i + 1].min, false, wire);
      if (wire && poly.length >= 2) geometry += path([poly[0], poly[poly.length - 1]]);
      if (!wire && poly.length >= 3) geometry += path(poly) + "Z";
    }
    if (geometry) result.push({ color: bands[i].color, geometry });
  }
  return result;
}
