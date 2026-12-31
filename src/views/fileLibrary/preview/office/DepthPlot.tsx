import type { ReactNode } from "react";
import { formatValue, stackSeries, valueScale, type ChartData } from "./chartModel";
import { camera, shadeColor, type Point3 } from "./chartProjection";
import { type PlotProps, truncate } from "./CartesianPlot";
import { num } from "./parts";
import { surfaceBands } from "./surfaceBands";
import { enabled } from "./officeColors";

export function depthScale(data: ChartData) {
  const series = stackSeries(data.series);
  const first = series[0];
  const scale = valueScale(
    series.flatMap((s) => s.points.flatMap((p) => (s.stacked ? [p.top, p.bottom] : [p.top]))),
    first.axis,
    first.kind === "bar" || first.kind === "area" || first.stacked
  );
  const code = first.percent ? "0%" : (first.axis?.a?.formatCode ?? first.src.a?.formatCode);
  const ticks = scale.ticks.map((v) => ({ v, label: formatValue(v, code) }));
  const bands = ticks.slice(1).map((t, i) => ({
    min: ticks[i].v,
    label: ticks[i].label + "–" + t.label,
    color: data.bandColors[i] ?? series[i % series.length].fill,
    line: false,
  }));
  return { series, ticks, bands, ratio: scale.ratio };
}

export function DepthPlot({ data, width, height }: PlotProps) {
  const { series, ticks, bands, ratio } = depthScale(data);
  const first = series[0],
    plot = first.plot.a;
  const horizontal = plot?.dir === "bar";
  const bar = first.kind === "bar",
    surface = first.kind === "surface";
  const wire = enabled(plot?.wireframe);
  const contour = plot?.type === "surface";
  const layers = first.stacked || (bar && plot?.grouping !== "standard") ? 1 : series.length;
  const n = data.categories.length;
  const left = Math.min(
    width * 0.29,
    horizontal || contour ? 90 : Math.max(34, ...ticks.map((t) => t.label.length * 6.8 + 12))
  );
  const w = Math.max(20, width - left - 24),
    h = Math.max(20, height - 31);
  const { project, front, side, below } = camera(
    contour ? { rotX: "90", rotY: "0", perspective: "0" } : data.view!,
    w,
    h,
    layers
  );
  const back = 1 - front;
  const reverse = first.xAxis?.a?.dir === "maxMin";
  const category = (i: number) => {
    const f = bar || n === 1 ? (i + 0.5) / n : i / (n - 1);
    return reverse ? 1 - f : f;
  };
  const xyz = (c: number, v: number, z: number): Point3 => (horizontal ? [ratio(v), c, z] : [c, ratio(v), z]);
  const path = (pts: Point3[]) =>
    "M" +
    pts
      .map((p) => {
        const { x, y } = project(p);
        return x + "," + y;
      })
      .join("L");
  const faces: { depth: number; node: ReactNode }[] = [];
  const labels: ReactNode[] = [];
  const wall = (pts: Point3[], color: string, tip: string, shade = 0) => {
    const fill = shadeColor(color, shade);
    const points = path(pts);
    faces.push({
      depth: pts.reduce((sum, p) => sum + project(p).z, 0) / pts.length,
      node: (
        <path
          key={faces.length}
          d={points + "Z"}
          fill={fill}
          stroke={fill}
          strokeWidth={0.45}
          strokeLinejoin="round"
        >
          <title>{tip}</title>
        </path>
      ),
    });
  };
  const gap = num(plot?.gapDepth, 150, 0, 500) / 100;
  const thickness = 1 / (1 + gap) / layers;
  const clustered = bar && !first.stacked && layers === 1 ? series.length : 1;
  const slot = 1 / n / (clustered + num(plot?.gap, 150, 0, 500) / 100);
  const rowMaps = series.map((s) => new Map(s.points.map((p) => [p.i, p])));
  series.forEach((s, j) => {
    const center = layers === 1 ? 0.5 : (j + 0.5) / layers;
    const z0 = center - thickness / 2,
      z1 = center + thickness / 2;
    const near = front ? z1 : z0,
      far = front ? z0 : z1;
    s.points.forEach((p, index) => {
      const c = category(p.i),
        value = formatValue(p.value, s.src.a?.formatCode);
      const tip = s.name + " · " + data.categories[p.i] + " · " + value;
      if (bar) {
        if (ratio(p.top) === ratio(p.bottom)) return;
        const a = c + (clustered > 1 ? j - (clustered - 1) / 2 : 0) * slot;
        const lo = a - slot / 2,
          hi = a + slot / 2;
        const bottom = p.bottom,
          top = p.top;
        const cap = ratio(top) > ratio(bottom) !== (horizontal ? side === 1 : below) ? top : bottom;
        const edge = horizontal ? (below ? lo : hi) : side ? lo : hi;
        wall(
          [xyz(lo, bottom, near), xyz(hi, bottom, near), xyz(hi, top, near), xyz(lo, top, near)],
          p.color,
          tip
        );
        wall(
          [xyz(edge, bottom, near), xyz(edge, bottom, far), xyz(edge, top, far), xyz(edge, top, near)],
          p.color,
          tip,
          horizontal ? 0.23 : -0.24
        );
        wall(
          [xyz(lo, cap, near), xyz(hi, cap, near), xyz(hi, cap, far), xyz(lo, cap, far)],
          p.color,
          tip,
          horizontal ? -0.24 : 0.23
        );
        const label =
          plot?.labels === "showPercent"
            ? formatValue(p.amount, "0%")
            : plot?.labels === "showCatName"
              ? data.categories[p.i]
              : value;
        const length = Math.abs(ratio(top) - ratio(bottom)) * (horizontal ? w : h);
        if (
          plot?.labels &&
          slot * (horizontal ? h : w) > (horizontal ? 10 : label.length * 6) &&
          length > (horizontal ? label.length * 6 : 15)
        ) {
          const at = project(xyz(a, (bottom + top) / 2, near));
          labels.push(
            <text
              key={labels.length}
              x={at.x}
              y={at.y + 3.5}
              textAnchor="middle"
              stroke="#fff"
              strokeWidth="2"
              paintOrder="stroke"
            >
              {label}
            </text>
          );
        }
        return;
      }
      const prev = s.points[index - 1];
      if (!prev || (p.i !== prev.i + 1 && !s.bridgeGaps)) return;
      const start = category(prev.i);
      if (surface) {
        const p0 = rowMaps[j - 1]?.get(prev.i),
          p1 = rowMaps[j - 1]?.get(p.i);
        if (!p0 || !p1 || layers < 2) return;
        const a = (j - 1) / (layers - 1),
          b = j / (layers - 1);
        const cell: Point3[] = [
          [start, p0.top, a],
          [c, p1.top, a],
          [c, p.top, b],
          [start, prev.top, b],
        ];
        const position = ([x, y, z]: Point3): Point3 => [x, ratio(y), z];
        const segments = surfaceBands(
          cell,
          bands.length ? bands : [{ min: 0, color: s.fill }],
          wire,
          (raw) => {
            const polygon = raw.map(position);
            // Folded triangles may face opposite directions on screen.
            // Normalize winding so their overlapping fills cannot cancel.
            const points = polygon.map(project);
            const area = points.reduce((sum, p, i) => {
              const q = points[(i + 1) % points.length];
              return sum + p.x * q.y - q.x * p.y;
            }, 0);
            return path(area < 0 ? polygon.reverse() : polygon);
          }
        );
        faces.push({
          depth: cell.reduce((v, p) => v + project(position(p)).z, 0) / 4,
          node: (
            <g key={faces.length}>
              <title>{tip}</title>
              {segments.map(({ color, geometry }, i) => (
                <path
                  key={i}
                  d={geometry}
                  fill={wire ? "none" : color}
                  stroke={color}
                  strokeWidth={wire ? 1.45 : 0.65}
                  strokeLinejoin="round"
                />
              ))}
              {!wire && (
                <path d={path(cell.map(position)) + "Z"} fill="none" stroke="#182f5240" strokeWidth=".75" />
              )}
            </g>
          ),
        });
        return;
      }
      const a = xyz(start, prev.top, near),
        b = xyz(c, p.top, near);
      const d = xyz(start, prev.top, far),
        e = xyz(c, p.top, far);
      if (s.kind === "area") {
        wall([a, b, xyz(c, p.bottom, near), xyz(start, prev.bottom, near)], s.fill, tip);
        const k = side ? prev : p,
          x = side ? start : c;
        if ((!side && index === s.points.length - 1) || (side && index === 1))
          wall(
            [xyz(x, k.top, near), xyz(x, k.top, far), xyz(x, k.bottom, far), xyz(x, k.bottom, near)],
            s.fill,
            tip,
            -0.24
          );
        wall([a, b, e, d], s.fill, tip, 0.24);
      } else {
        wall([a, b, e, d], s.fill, tip);
        const edge = [a, b].map((v) => project(v));
        faces.push({
          depth: (edge[0].z + edge[1].z) / 2 - 0.001,
          node: (
            <path
              key={faces.length}
              d={path([a, b])}
              fill="none"
              stroke={shadeColor(s.fill, -0.22)}
              strokeWidth="2.5"
            >
              <title>{tip}</title>
            </path>
          ),
        });
      }
    });
  });
  const stride = Math.max(1, Math.ceil((n * (horizontal ? 14 : 40)) / (horizontal ? h : w)));
  const outer = project([0, 0, front]).x < project([1, 0, front]).x ? 0 : 1;
  return (
    <g
      transform={"translate(" + left + " 9)"}
      fontSize="10.5"
      fill="#364a61"
      data-chart-series={first.kind}
      data-chart-depth={layers}
    >
      <path
        fill="#f3f6fa"
        d={
          path([
            [0, 0, 0],
            [0, 0, 1],
            [1, 0, 1],
            [1, 0, 0],
          ]) + "Z"
        }
      />
      <g data-chart-axis="value">
        {contour
          ? series.map((s, j) => (
              <text key={j} textAnchor="end" x={-6} y={h * (1 - j / Math.max(1, layers - 1)) + 3}>
                {truncate(s.name, left - 9)}
              </text>
            ))
          : ticks.map(({ v, label }, index) => {
              const a = xyz(horizontal ? 0 : outer, v, front),
                pt = project(a);
              const grid = horizontal
                ? [a, xyz(0, v, back), xyz(1, v, back)]
                : [a, xyz(outer, v, back), xyz(1 - outer, v, back)];
              return (
                <g key={index}>
                  <path fill="none" stroke={v === 0 ? "#96a6b8" : "#d3dce7"} d={path(grid)} />
                  <text
                    x={pt.x - (horizontal ? 0 : 6)}
                    y={pt.y + (horizontal ? 15 : 4)}
                    textAnchor={horizontal ? "middle" : "end"}
                  >
                    {label}
                  </text>
                </g>
              );
            })}
      </g>
      {data.categories.map((label, i) => {
        if (i % stride) return null;
        const c = category(i);
        const pt = project(horizontal ? [outer, c, front] : [c, 0, front]);
        return (
          <text
            key={i}
            x={pt.x - (horizontal ? 6 : 0)}
            y={pt.y + (horizontal ? 3 : 15)}
            textAnchor={horizontal ? "end" : "middle"}
          >
            {truncate(
              label,
              horizontal ? left - 9 : Math.min((w * stride) / Math.max(1, bar ? n : n - 1), bar ? 100 : 60)
            )}
          </text>
        );
      })}
      <g data-depth-faces="">{faces.sort((a, b) => b.depth - a.depth).map((f) => f.node)}</g>
      {labels}
    </g>
  );
}
