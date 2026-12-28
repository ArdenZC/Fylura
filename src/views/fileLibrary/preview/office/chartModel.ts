import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { child, num } from "./parts";
import { officeColors } from "./officeColors";
import { cellText } from "./sheetFormats";

export const textOf = (n?: N) => child(n, "t")?.t ?? "";
export const members = (n: N | undefined, k: string) => n?.c?.filter((m) => m.k === k) ?? [];
export function formatValue(v: number, code?: string) {
  const label = cellText(String(v), "n", code, false);
  if (label && label !== String(v)) return label;
  return Math.abs(v) > 1e8
    ? v.toExponential(2)
    : Number(v.toPrecision(7)).toLocaleString("en-US", { maximumFractionDigits: 5 });
}
const cache = (series: N, key: string) => {
  const points = new Map<number, N>();
  for (const p of members(child(series, key), "t")) {
    const i = Number(p.a?.idx);
    if (Number.isInteger(i) && i >= 0 && i < 512) points.set(i, p);
  }
  return points;
};
export function chartData(chart: N, theme: N[], unnamed: string) {
  const { drawing } = officeColors(theme);
  const color = (n: N, i: number) =>
    drawing(child(n, "solidFill")) ??
    drawing({ k: "solidFill", c: [{ k: "schemeClr", a: { val: "accent" + ((i % 6) + 1) } }] })!;
  const axes = members(chart, "axis");
  const names = new Map<number, string>();
  let count = 0;
  const series = members(chart, "plot")
    .flatMap((plot) => members(plot, "series").map((src) => ({ plot, src })))
    .slice(0, 24)
    .map(({ plot, src }, index) => {
      const kind = plot.a?.type?.replace(/3D$/, "");
      const axis = axes.find((a) => a.a?.id === plot.a?.id);
      const xAxis = axes.find((a) => a.a?.id === plot.a?.x);
      const gradient = child(src, "gradFill");
      const stops = members(gradient, "gs")
        .slice(0, 16)
        .flatMap((stop) => {
          const color = drawing(stop);
          return color ? [{ color, offset: num(stop.a?.pos, 0, 0, 100000) / 100000 }] : [];
        })
        .sort((a, b) => a.offset - b.offset);
      const angle = num(child(gradient, "lin")?.a?.ang, 0, 0, 21600000) / 60000;
      const fill = stops[0]?.color ?? color(src, Math.floor(num(src.a?.idx, index)));
      const markerStyle = child(src, "spPr");
      const edge = child(markerStyle, "ln");
      const paint = (node?: N) => (child(node, "noFill") ? "none" : drawing(child(node, "solidFill")));
      const connector =
        !child(child(src, "ln"), "noFill") &&
        (kind !== "scatter" ||
          ["line", "lineMarker", "smooth", "smoothMarker"].includes(plot.a?.dir ?? ""));
      const noMarker =
        kind === "area" ||
        (kind === "radar" && plot.a?.dir !== "marker") ||
        ["0", "false"].includes(plot.a?.marker ?? "") ||
        (kind === "scatter" && ["line", "smooth"].includes(plot.a?.dir ?? ""));
      const categories = cache(src, "categories"),
        coords = cache(src, "coordinates");
      const implicitX = kind === "bubble" && !child(src, "coordinates");
      for (const [i, node] of categories) {
        count = Math.max(count, i + 1);
        if (node.t && !names.has(i)) names.set(i, node.t);
      }
      const points = [];
      for (const [i, point] of cache(src, "values")) {
        if (!point.t?.trim()) continue;
        const value = Number(point.t);
        const size = kind === "bubble" ? Number(point.a?.sz) : 0;
        if (kind === "bubble" && !(size > 0 && size < 1e100)) continue;
        // A missing X source uses one-based ordinal coordinates. Holes in
        // an explicit X source stay holes, even when the entire cache is empty.
        const x = implicitX
          ? i + 1
          : kind === "scatter" || kind === "bubble"
            ? Number(coords.get(i)?.t?.trim() || NaN)
            : i;
        if (!Number.isFinite(x) || !Number.isFinite(value) || Math.abs(value) > 1e100 || Math.abs(x) > 1e100)
          continue;
        points.push({
          i,
          x,
          value,
          size,
          explosion: num(point.a?.explosion ?? src.a?.explosion, 0, 0, 400) / 100,
          color:
            kind === "pie" || kind === "doughnut"
              ? color(point, i)
              : (drawing(child(point, "solidFill")) ?? fill),
        });
        count = Math.max(count, i + 1);
      }
      const grouping = plot.a?.grouping;
      if (chart.a?.state === "zero" && (kind === "line" || kind === "area") && points.length) {
        const present = new Set(points.map((p) => p.i));
        for (const i of categories.keys())
          if (!present.has(i)) points.push({ i, x: i, value: 0, color: fill, explosion: 0, size: 0 });
      }
      return {
        plot,
        src,
        kind,
        axis,
        xAxis,
        fill,
        stops,
        angle,
        connector,
        markerPaint: {
          fill: paint(markerStyle),
          stroke: paint(edge),
          strokeWidth: edge?.a?.w ? num(edge.a.w, 9525, 0, 190500) / 9525 : undefined,
        },
        marker: src.a?.marker ?? (noMarker ? "none" : "circle"),
        bridgeGaps: chart.a?.state === "span",
        name: textOf(src) || unnamed + " " + (index + 1),
        percent: grouping === "percentStacked",
        stacked: grouping === "stacked" || grouping === "percentStacked",
        points: points.sort((a, b) => a.i - b.i),
      };
    })
    .filter((s) => s.points.length);
  const categories = Array.from({ length: count }, (_, i) => names.get(i) ?? String(i + 1));
  const surface = series[0]?.kind === "surface";
  const view = surface || series[0]?.plot.a?.type?.endsWith("3D") ? (chart.a ?? {}) : undefined;
  const bandColors = surface ? Array.from({ length: 10 }, (_, i) => color({ k: "series" }, i)) : [];
  return { series, categories, view, bandColors, title: textOf(chart), legend: chart.a?.legend };
}
export type ChartData = ReturnType<typeof chartData>;
export type Series = ChartData["series"][number];

export function valueScale(vals: number[], axis?: N, zero = true, padding = 0) {
  let lo = zero ? 0 : Infinity,
    hi = zero ? 0 : -Infinity;
  for (const v of vals) {
    lo = Math.min(lo, v);
    hi = Math.max(hi, v);
  }
  if (!Number.isFinite(lo) || !Number.isFinite(hi)) {
    lo = 0;
    hi = 1;
  }
  if (lo === hi) {
    if (lo === 0) hi = 1;
    else {
      lo -= Math.abs(lo) * 0.1;
      hi += Math.abs(hi) * 0.1;
    }
  }
  // Reserve a radius at each automatic end of bubble axes. Fixed limits
  // below still take precedence and the plot clips at those limits.
  if (padding > 0 && padding < 0.5) {
    const margin = ((hi - lo) * padding) / (1 - 2 * padding);
    lo -= margin;
    hi += margin;
  }
  const lim = (s: string | undefined, fallback: number) =>
    s && Number.isFinite(+s) && Math.abs(+s) < 1e100 ? +s : fallback;
  const start = lim(axis?.a?.min, lo),
    end = lim(axis?.a?.max, hi);
  if (start < end) {
    lo = start;
    hi = end;
  }
  const raw = Math.max(1e-100, (hi - lo) / 5);
  const unit = 10 ** Math.floor(Math.log10(raw));
  const fixed = lo === start && hi === end && axis?.a?.min !== undefined && axis.a.max !== undefined;
  const custom = Number(axis?.a?.gap);
  const intervals = [1, 2, 2.5, 5, 10].map((v) => unit * v);
  const exact = intervals.find((v) => {
    const divisions = (hi - lo) / v;
    return (
      divisions >= 4 - 1e-8 && divisions <= 7 + 1e-8 && Math.abs(divisions - Math.round(divisions)) < 1e-8
    );
  });
  const step =
    custom > 0 && (hi - lo) / custom <= 9 && custom <= hi - lo
      ? custom
      : fixed
        ? (exact ?? (hi - lo) / 5)
        : (intervals.find((v) => v >= raw * (1 - 1e-9)) ?? 10 * unit);
  if (axis?.a?.min === undefined) lo = Math.floor(lo / step + 1e-9) * step;
  if (axis?.a?.max === undefined) hi = Math.ceil(hi / step - 1e-9) * step;
  if (!(hi > lo)) {
    lo = 0;
    hi = 1;
  }
  const reverse = axis?.a?.dir === "maxMin";
  const ratio = (v: number) => {
    // Let the clip path cut bubbles at manual bounds instead of pinning
    // distant out-of-range points onto the edge of the plotted data.
    const f = Math.max(-padding, Math.min(1 + padding, (v - lo) / (hi - lo)));
    return reverse ? 1 - f : f;
  };
  const ticks = Array.from({ length: Math.min(10, Math.ceil((hi - lo) / step) + 1) }, (_, i) =>
    Number(((fixed ? lo : Math.ceil(lo / step - 1e-8) * step) + i * step).toPrecision(10))
  ).filter((n) => n <= hi + step * 1e-8 && n >= lo - step * 1e-8);
  return { ratio, ticks };
}

// Positive and negative bar stacks each start at zero. Area series share
// the preceding contour, including at negative points. Keep holes in the
// source indexes so a missing point never shifts the rest of the series.
export function stackSeries(series: Series[]) {
  const sums = new Map<N, Map<string, number>>();
  const totals = new Map<N, Map<number, number>>();
  for (const s of series) {
    if (!s.percent) continue;
    const total = totals.get(s.plot) ?? new Map<number, number>();
    for (const p of s.points) total.set(p.i, (total.get(p.i) ?? 0) + Math.abs(p.value));
    totals.set(s.plot, total);
  }
  return series.map((s) => {
    const group = sums.get(s.plot) ?? new Map<string, number>();
    sums.set(s.plot, group);
    const points = s.points.map((p) => {
      const key = (s.kind === "bar" && p.value < 0 ? "-" : "+") + p.i;
      const bottom = s.stacked ? (group.get(key) ?? 0) : 0;
      const amount = p.value / (totals.get(s.plot)?.get(p.i) || 1);
      const top = bottom + amount;
      if (s.stacked) group.set(key, top);
      return { ...p, amount, bottom, top };
    });
    return { ...s, points };
  });
}
