import type { OfficeNode } from "../../../../types/fileWorkspace";
import { num } from "./parts";
import { enabled } from "./officeColors";

export type Point3 = [number, number, number];
const radians = Math.PI / 180;
export const fmt = (v: number) => Math.round(v * 100) / 100;

// Coordinates in the plot box are fractions of the respective axes. X goes
// right, Y up and Z from the first series towards the back of the chart.
export function camera(view: NonNullable<OfficeNode["a"]>, width: number, height: number, layers: number) {
  const pitch = num(view.rotX, 15, -90, 90) * radians;
  const yaw = num(view.rotY, 20, 0, 360) * radians;
  const oblique = enabled(view.rAngAx);
  const sx = Math.sin(yaw),
    cx = Math.cos(yaw),
    sy = Math.sin(pitch),
    cy = Math.cos(pitch);
  const depth = Math.min(
    2.4,
    (num(view.depthPercent, 100, 20, 2000) / 100) *
      (layers === 1 ? 0.16 : Math.min(0.95, 0.4 + layers * 0.075))
  );
  const aspect = num(view.hPercent, (100 * height) / width, 5, 500) / 100;
  const perspective = num(view.perspective, 30, 0, 240) / 240;
  function rotate([x, y, z]: Point3) {
    x -= 0.5;
    y = (y - 0.5) * aspect;
    z = (z - 0.5) * depth;
    if (oblique) return { x: x + z * sx, y: -y - z * sy, z: z - x * sx - y * sy };
    const along = z * cx - x * sx;
    const far = along * cy - y * sy;
    const scale = 1 / (1 + (perspective * far) / Math.hypot(1, depth, aspect));
    return { x: (x * cx + z * sx) * scale, y: (-y * cy - along * sy) * scale, z: far };
  }
  const corners = [0, 1].flatMap((x) => [0, 1].flatMap((y) => [0, 1].map((z) => rotate([x, y, z]))));
  const range = (k: "x" | "y") => {
    const values = corners.map((v) => v[k]);
    const start = Math.min(...values);
    const span = Math.max(1e-6, Math.max(...values) - start);
    return (v: number) => (v - start) / span;
  };
  const x = range("x"),
    y = range("y");
  function project(p: Point3) {
    const v = rotate(p);
    return { x: fmt(x(v.x) * width), y: fmt(y(v.y) * height), z: v.z };
  }
  return { project, front: !oblique && cx < 0 ? 1 : 0, side: sx < 0 ? 1 : 0, below: sy < 0 };
}

export function shadeColor(color: string, amount: number) {
  const rgb = /^#[a-f\d]{6}$/i.test(color)
    ? [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16))
    : color.match(/[\d.]+/g)?.map(Number);
  if (!rgb || rgb.length < 3) return color;
  const channels = rgb
    .slice(0, 3)
    .map((c) => Math.round(amount < 0 ? c * (1 + amount) : c + (255 - c) * amount));
  return "rgba(" + channels.join(",") + "," + (rgb[3] ?? 1) + ")";
}
