import { useId } from "react";
import { ChartMarker } from "./chartMarker";
import { type ChartData, formatValue, stackSeries, textOf, valueScale } from "./chartModel";
import { num } from "./parts";

export const truncate = (label: string, room: number) => {
  const capacity = Math.max(1, Math.floor(room / 6.8));
  let used = 0,
    out = "";
  for (const c of label) {
    used += c.charCodeAt(0) > 255 ? 1.85 : 1;
    if (used > capacity) return out + "…";
    out += c;
  }
  return out;
};

export type PlotProps = { data: ChartData; width: number; height: number };
const at = (n: number) => +n.toFixed(3);
function polyline(points: { x: number; y: number }[], smooth: boolean) {
  return points
    .map(({ x, y }, i) => {
      if (!i) return "M" + at(x) + " " + at(y);
      if (!smooth) return "L" + at(x) + " " + at(y);
      const prev = points[i - 1],
        mid = at((x + prev.x) / 2);
      return "C" + mid + " " + at(prev.y) + " " + mid + " " + at(y) + " " + at(x) + " " + at(y);
    })
    .join(" ");
}
export function CartesianPlot({ data, width, height }: PlotProps) {
  const chartId = useId();
  const { categories } = data,
    series = stackSeries(data.series);
  const horiz = series[0].plot.a?.dir === "bar";
  const bubble = series[0].kind === "bubble";
  const scatter = series[0].kind === "scatter" || bubble;
  const largest = bubble ? Math.max(...series.flatMap((s) => s.points.map((p) => p.size))) : 0;
  const padding = bubble ? num(series[0].plot.a?.sz, 100, 0, 300) / 1000 : 0;
  // Combination charts often serialize the secondary (right) bar series first.
  const axes = Array.from(new Set(series.map((s) => s.axis))).slice(0, 2);
  if (!horiz && axes.length === 2 && (axes[0]?.a?.pos === "r" || axes[1]?.a?.pos === "l")) axes.reverse();
  const numericX = valueScale(
    series.flatMap((s) => s.points.map((p) => p.x)),
    series[0].xAxis,
    false,
    padding
  );
  const scales = axes.map((a) => {
    const own = series.filter((s) => s.axis === a);
    const scale = valueScale(
      own.flatMap((s) => s.points.flatMap((p) => (s.stacked ? [p.top, p.bottom] : [p.top]))),
      a,
      own.some((s) => s.kind === "bar" || s.kind === "area" || s.stacked),
      padding
    );
    const format = a?.a?.formatCode;
    const code = own.some((s) => s.percent)
      ? "0%"
      : format && format !== "General"
        ? format
        : own[0].src.a?.formatCode;
    return { ...scale, title: textOf(a), labels: scale.ticks.map((v) => formatValue(v, code)) };
  });
  const primary = series.find((s) => s.axis === axes[0]) ?? series[0];
  const xTitle = horiz ? scales[0].title : textOf(primary.xAxis);
  const sideTitle = horiz ? textOf(primary.xAxis) : "";
  // DrawingML stores clockwise angles in 1/60000 degree. Do not turn
  // automatic layout sentinels or malformed values into vertical text.
  const rotation = Number(primary.xAxis?.a?.rot);
  const angle = !horiz && Math.abs(rotation) <= 5400000 ? rotation / 60000 : 0;
  const sin = Math.abs(Math.sin((angle * Math.PI) / 180));
  const cos = Math.cos((angle * Math.PI) / 180);
  const tickLabels = scatter
    ? numericX.ticks.map((v) => formatValue(v, primary.xAxis?.a?.formatCode))
    : categories;
  const tickWidth = (label: string) =>
    Array.from(label).reduce((n, c) => n + (c.charCodeAt(0) > 255 ? 13 : 7), 0);
  const baseHeight = height - 36 - (xTitle ? 16 : 0);
  const tickLength = angle
    ? Math.min(height * 0.32, width * 0.25, Math.max(0, ...tickLabels.map(tickWidth)))
    : 0;
  const extra = Math.min(Math.max(0, baseHeight - 24), Math.ceil(sin * tickLength));
  const axisWidth = (i: number) =>
    Math.min(
      width * 0.24,
      Math.max(32, ...(scales[i]?.labels ?? []).map((s) => s.length * 6.6 + 12)) + (scales[i]?.title ? 16 : 0)
    );
  const left = horiz
    ? Math.min(118, width * 0.27) + (sideTitle ? 16 : 0)
    : Math.max(axisWidth(0), angle < 0 ? tickLength * cos + 6 : 0);
  const right = Math.max(axes.length > 1 ? axisWidth(1) : 15, angle > 0 ? tickLength * cos + 6 : 0);
  const w = Math.max(20, width - left - right),
    h = Math.max(24, baseHeight - extra);
  const maxRadius = Math.min(w, h) * padding;
  const clip = chartId + "-bounds";
  const bars = series.filter((s) => s.kind === "bar");
  const slots = Math.max(1, categories.length);
  const onTicks = !bars.length && slots > 1 && primary.axis?.a?.anchor === "midCat";
  const band = (horiz ? h : w) / (onTicks ? slots - 1 : slots);
  const reverse = primary.xAxis?.a?.dir === "maxMin";
  const center = (i: number) => ((reverse !== horiz ? slots - i - 1 : i) + (onTicks ? 0 : 0.5)) * band;
  // Neighboring rotated labels fit if their projected heights or widths clear.
  const spacing = angle ? Math.min(15 / sin, tickLength * cos + 15) : horiz ? 17 : 40;
  const xStep = Math.max(1, Math.ceil(spacing / band));
  const xTicks = scatter
    ? numericX.ticks.map((v, i) => ({
        pos: numericX.ratio(v) * w,
        label: tickLabels[i],
      }))
    : categories.map((v, i) => ({ pos: center(i), label: v })).filter((_, i) => i % xStep === 0);
  return (
    <g transform={"translate(" + left + " 11)"} fontSize="11" fill="#526276">
      {bubble && (
        <defs>
          <clipPath id={clip}>
            <rect width={w} height={h} />
          </clipPath>
        </defs>
      )}
      {scales.map(({ ticks, labels, ratio, title }, idx) => (
        <g key={idx} data-chart-axis={idx}>
          {ticks.map((v, i) => {
            const x = horiz ? w * ratio(v) : idx ? w : 0,
              y = horiz ? h : h * (1 - ratio(v));
            return (
              <g key={i}>
                {!idx && <line x1={x} y1={y} x2={horiz ? x : w} y2={horiz ? 0 : y} stroke="#e0e6ed" />}
                <text
                  textAnchor={horiz ? "middle" : idx ? "start" : "end"}
                  x={horiz ? x : idx ? w + 7 : -7}
                  y={y + (horiz ? 16 : 4)}
                >
                  {truncate(labels[i], horiz ? 50 : axisWidth(idx) - 9 - (title ? 16 : 0))}
                </text>
              </g>
            );
          })}
          {title && !horiz && (
            <text
              textAnchor="middle"
              transform={"translate(" + (idx ? w + right - 9 : 10 - left) + " " + h / 2 + ") rotate(-90)"}
            >
              {truncate(title, h)}
            </text>
          )}
        </g>
      ))}
      {xTicks.map(({ pos, label }, i) => {
        // Ticks at a plot boundary have no half-band margin outside the chart.
        const edge = !horiz && (pos < 0.01 || pos > w - 0.01);
        const room = scatter ? w / xTicks.length : band * xStep;
        if (angle) {
          return (
            <text
              key={i}
              transform={`translate(${pos} ${h + 11}) rotate(${angle})`}
              dominantBaseline="central"
              textAnchor={angle < 0 ? "end" : "start"}
            >
              {truncate(label, Math.min(tickLength, extra / sin + 6))}
            </text>
          );
        }
        return (
          <text
            key={i}
            textAnchor={horiz ? "end" : edge ? (pos < 0.01 ? "start" : "end") : "middle"}
            x={horiz ? -6 : pos}
            y={horiz ? pos + 4 : h + 17}
          >
            {truncate(label, horiz ? left - 10 - (sideTitle ? 16 : 0) : (edge ? room / 2 : room) - 5)}
          </text>
        );
      })}
      {sideTitle && (
        <text textAnchor="middle" transform={`translate(${10 - left} ${h / 2}) rotate(-90)`}>
          {truncate(sideTitle, h)}
        </text>
      )}
      {xTitle && (
        <text x={w / 2} y={h + 34 + extra} textAnchor="middle">
          {truncate(xTitle, w)}
        </text>
      )}
      <line y1={h} y2={h} x2={w} stroke="#bec9d5" />
      {series
        .slice()
        .sort(
          (a, b) =>
            Number(b.kind === "area") - Number(a.kind === "area") ||
            Number(b.kind === "bar") - Number(a.kind === "bar")
        )
        .map((s, j) => {
          const axis = scales[axes.indexOf(s.axis)] ?? scales[0],
            kind = s.kind;
          const cluster = bars.filter((b) => b.plot === s.plot);
          const count = s.stacked ? 1 : Math.max(1, cluster.length);
          // Excel measures both the cluster gap and overlap in individual bar widths.
          const pitch = 1 - num(s.plot.a?.overlap, 0, -100, 100) / 100;
          const size = band / (1 + (count - 1) * pitch + num(s.plot.a?.gap, 150, 0, 500) / 100);
          const offset = (s.stacked ? 0 : cluster.indexOf(s) - (count - 1) / 2) * size * pitch;
          const gradient = s.stops.length >= 2 ? chartId + "-series-" + j : undefined;
          const paint = gradient ? "url(#" + gradient + ")" : s.fill;
          const markerRadius =
            (num(s.src.a?.sz, 0, 0, 72) * 2) / 3 ||
            (kind === "scatter" ? 3.8 : s.points.length > 60 ? 1.3 : 3.4);
          const points = s.points.map((p) => {
            const category = center(p.i);
            const x = scatter ? numericX.ratio(p.x) * w : horiz ? axis.ratio(p.top) * w : category;
            const y = horiz ? category : h * (1 - axis.ratio(p.top));
            const base = horiz ? axis.ratio(p.bottom) * w : h * (1 - axis.ratio(p.bottom));
            const name = scatter ? String(p.x) : categories[p.i];
            const value = formatValue(p.value, s.src.a?.formatCode);
            return {
              ...p,
              x,
              y,
              base,
              tip: s.name + " · " + name + " · " + value + (p.size ? " · " + formatValue(p.size) : ""),
              label:
                s.plot.a?.labels === "showBubbleSize" && p.size
                  ? formatValue(p.size)
                  : s.plot.a?.labels === "showCatName"
                    ? name
                    : s.percent
                      ? formatValue(p.amount, "0%")
                      : value,
            };
          });
          const runs: (typeof points)[] = [];
          for (const p of points) {
            const last = runs.at(-1);
            if (!last || (!s.bridgeGaps && last.at(-1)!.i + 1 !== p.i)) runs.push([p]);
            else last.push(p);
          }
          return (
            <g key={j} data-chart-series={kind} clipPath={bubble ? "url(#" + clip + ")" : undefined}>
              {gradient && (
                <defs>
                  <linearGradient id={gradient} gradientTransform={"rotate(" + s.angle + " .5 .5)"}>
                    {s.stops.map((stop, i) => (
                      <stop key={i} offset={stop.offset} stopColor={stop.color} />
                    ))}
                  </linearGradient>
                </defs>
              )}
              {kind !== "bar" &&
                kind !== "bubble" &&
                runs.map((run, i) => {
                  const line = polyline(
                    run,
                    s.src.a?.smooth === "1" || s.plot.a?.dir?.startsWith("smooth") === true
                  );
                  if (kind === "area")
                    return (
                      <path
                        key={i}
                        d={
                          line +
                          " " +
                          run
                            .slice()
                            .reverse()
                            .map((p) => "L" + at(p.x) + " " + at(p.base))
                            .join(" ") +
                          " Z"
                        }
                        fill={paint}
                        fillOpacity=".82"
                      />
                    );
                  return (
                    s.connector && (
                      <path
                        key={i}
                        d={line}
                        stroke={s.fill}
                        fill="none"
                        strokeWidth={s.src.a?.w ? num(s.src.a.w, 19050, 0, 190500) / 9525 : 2.3}
                        strokeLinejoin="round"
                      />
                    )
                  );
                })}
              {points.map((p) => (
                <g key={p.i}>
                  {kind === "bubble" ? (
                    <circle
                      cx={p.x}
                      cy={p.y}
                      r={largest ? maxRadius * Math.sqrt(p.size / largest) : 0}
                      fill={p.color}
                      stroke="white"
                      strokeWidth={0.7}
                    >
                      <title>{p.tip}</title>
                    </circle>
                  ) : kind === "bar" ? (
                    <rect
                      x={horiz ? Math.min(p.x, p.base) : p.x + offset - size / 2}
                      y={horiz ? p.y + offset - size / 2 : Math.min(p.y, p.base)}
                      width={horiz ? Math.abs(p.x - p.base) : size}
                      height={horiz ? size : Math.abs(p.y - p.base)}
                      fill={p.color === s.fill ? paint : p.color}
                    >
                      <title>{p.tip}</title>
                    </rect>
                  ) : (
                    <ChartMarker
                      x={p.x}
                      y={p.y}
                      r={markerRadius}
                      {...s.markerPaint}
                      color={p.color}
                      symbol={s.marker}
                      tip={p.tip}
                    />
                  )}
                  {!!s.plot.a?.labels && points.length < 32 && (
                    <text
                      x={horiz ? (p.x + p.base) / 2 : p.x + (kind === "bar" ? offset : 0)}
                      y={
                        horiz
                          ? p.y + offset + 4
                          : kind === "bubble"
                            ? p.y + 4
                            : s.stacked
                              ? (p.y + p.base) / 2 + 4
                              : p.y + (p.amount < 0 ? 12 : -6)
                      }
                      stroke="white"
                      strokeWidth="2.6"
                      paintOrder="stroke"
                      fill="#21374a"
                      textAnchor="middle"
                    >
                      {p.label}
                    </text>
                  )}
                </g>
              ))}
            </g>
          );
        })}
    </g>
  );
}
