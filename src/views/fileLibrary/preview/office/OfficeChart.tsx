import { useContext } from "react";
import type { OfficeNode as N } from "../../../../types/fileWorkspace";
import { chartData, formatValue, members, textOf, valueScale, type ChartData } from "./chartModel";
import { num } from "./parts";
import { CartesianPlot, truncate, type PlotProps } from "./CartesianPlot";
import { ChartMarker } from "./chartMarker";
import { DepthPie } from "./DepthPie";
import { DepthPlot, depthScale } from "./DepthPlot";
import { GraphicText } from "./graphicText";

const tau = Math.PI * 2;
const xy = (angle: number, r: number) => [Math.cos(angle) * r, Math.sin(angle) * r];
function wedge(a: number, b: number, r: number, inner: number) {
  const path = (start: number, end: number, size: number) =>
    xy(start, size).join(" ") +
    " A " +
    size +
    " " +
    size +
    " 0 " +
    (Math.abs(end - start) > Math.PI ? 1 : 0) +
    " " +
    (end > start ? 1 : 0) +
    " " +
    xy(end, size).join(" ");
  return "M " + path(a, b, r) + (inner ? " L " + path(b, a, inner) : " L 0 0") + " Z";
}
function RadialPlot({ data, width, height }: PlotProps) {
  const s = data.series[0],
    radar = s.kind === "radar";
  const ring = s.kind === "doughnut";
  const expansion = radar
    ? 0
    : Math.max(
        0,
        ...(ring ? data.series : [s]).flatMap((item) => item.points.map((p) => (p.value ? p.explosion : 0)))
      );
  const radius = Math.max(1, Math.min(width, height) / 2 - (radar ? 25 : 6)) / (1 + expansion);
  const hole = ring ? (radius * num(s.plot.a?.sz, 50, 10, 90)) / 100 : 0;
  const step = (radius - hole) / (ring ? data.series.length : 1);
  const n = data.categories.length;
  const angle = (i: number) => (tau * i) / n - Math.PI / 2;
  const radialScale = valueScale(
    data.series.flatMap((s) => s.points.map((p) => p.value)),
    s.axis
  );
  return (
    <g transform={"translate(" + width / 2 + " " + height / 2 + ")"} fontSize="11" textAnchor="middle">
      {radar &&
        radialScale.ticks.map((v) => (
          <g key={v}>
            <polygon
              points={data.categories
                .map((_, i) => xy(angle(i), radius * radialScale.ratio(v)).join(","))
                .join(" ")}
              fill="none"
              stroke={v === 0 ? "#7992ad" : "#d7dee8"}
            />
            <text x="8" y={-radius * radialScale.ratio(v) + 3} fill="#44596e" fontSize="9">
              {formatValue(v)}
            </text>
          </g>
        ))}
      {radar &&
        data.categories.map((name, i) => {
          const [x, y] = xy(angle(i), radius + 13);
          return (
            <g key={i}>
              <line stroke="#d7dee8" x2={x * 0.88} y2={y * 0.88} />
              <text fill="#526276" x={x} y={y + 4}>
                {truncate(name, 58)}
              </text>
            </g>
          );
        })}
      {data.series.map((s, index) => {
        const total = s.points.reduce((sum, p) => sum + Math.abs(p.value), 0);
        const inner = hole + step * index,
          r = inner + step;
        let rotation = (num(s.plot.a?.rot, 0, 0, 360) / 360 - 0.25) * tau;
        if (radar) {
          const pts = s.points.map((p) => xy(angle(p.i), radius * radialScale.ratio(p.value)));
          return (
            <g key={index} data-chart-series="radar">
              <polygon
                points={pts.map((p) => p.join(",")).join(" ")}
                stroke={s.connector ? s.fill : "none"}
                fill={s.plot.a?.dir === "filled" ? s.fill : "none"}
                fillOpacity=".8"
                strokeWidth={num(s.src.a?.w, 19050, 0, 190500) / 9525}
              />
              {pts.map(([x, y], i) => (
                <ChartMarker
                  key={i}
                  x={x}
                  y={y}
                  r={(num(s.src.a?.sz, 0, 0, 72) * 2) / 3 || 3}
                  color={s.points[i].color}
                  {...s.markerPaint}
                  symbol={s.marker}
                  tip={s.name + " · " + s.points[i].value}
                />
              ))}
            </g>
          );
        }
        if (!total || (!ring && index)) return null;
        return (
          <g key={index} data-chart-series={s.kind}>
            {s.points.map((p) => {
              const ratio = Math.abs(p.value) / total;
              if (!ratio) return null;
              const start = rotation;
              rotation += tau * ratio;
              const label = data.categories[p.i],
                value = formatValue(p.value, s.src.a?.formatCode);
              const percent = formatValue(ratio, "0%");
              const mid = (start + rotation) / 2;
              const [x, y] = xy(mid, ring ? (r + inner) / 2 : r * 0.67);
              const shift = p.explosion
                ? "translate(" + xy(mid, radius * p.explosion).join(" ") + ")"
                : undefined;
              return (
                <g key={p.i} transform={shift}>
                  <path
                    fill={p.color}
                    stroke="white"
                    strokeWidth="1.4"
                    d={wedge(start, Math.min(rotation, start + tau - 0.000001), r, inner)}
                  >
                    <title>{label + " · " + value + " · " + percent}</title>
                  </path>
                  {!!s.plot.a?.labels && ratio > 0.045 && (
                    <text x={x} y={y + 4} stroke="#fff" strokeWidth="2.5" paintOrder="stroke" fill="#122945">
                      {s.plot.a.labels === "showPercent"
                        ? percent
                        : s.plot.a.labels === "showCatName"
                          ? label
                          : value}
                    </text>
                  )}
                </g>
              );
            })}
          </g>
        );
      })}
    </g>
  );
}

function legendItems(data: ChartData) {
  const first = data.series[0];
  if (first.kind === "surface") return depthScale(data).bands;
  if (first.kind === "pie" || first.kind === "doughnut")
    return first.points.map((p) => ({ label: data.categories[p.i], color: p.color, line: false }));
  return data.series.map((s) => ({
    label: s.name,
    color: s.fill,
    line: s.kind === "line" || s.kind === "scatter" || (s.kind === "radar" && s.plot.a?.dir !== "filled"),
  }));
}

export function OfficeChart({
  node,
  theme,
  width,
  height,
}: {
  node: N;
  theme: N[];
  width: number;
  height: number;
}) {
  const t = useContext(GraphicText);
  const data = chartData(node, theme, t("previewChartSeries"));
  if (!data.series.length && node.a?.state === "hiddenSource") {
    const plot = members(node, "plot")[0]?.a;
    const kind = plot?.type?.replace(/3D$/, "");
    const name = kind === "bar"
      ? t(plot?.dir === "bar" ? "previewChartBar" : "previewChartColumn")
      : kind === "line"
        ? t("previewChartLine")
        : kind === "pie" ? t("previewChartPie") : t("previewOfficeChart");
    const labels = [data.title, ...members(node, "axis").map(textOf)].filter(Boolean);
    const count = Number(plot?.sz);
    const summary = Number.isInteger(count) && count > 0 && count <= 24
      ? name + " · " + t("previewChartSeriesCount").replace("{count}", String(count))
      : name;
    return (
      <div className="zc-office-unavailable" data-chart-hidden="true">
        <strong>{labels.join(" · ") || summary}</strong>
        {labels.length > 0 && <span>{summary}</span>}
        <span>{t("previewChartHiddenData")}</span>
      </div>
    );
  }
  if (!data.series.length) return <div className="zc-office-unavailable">{t("previewChartUnavailable")}</div>;
  const w = Math.max(240, width),
    h = Math.max(150, height);
  const title = data.title || t("previewOfficeChart");
  const radial = ["doughnut", "pie", "radar"].includes(data.series[0].kind ?? "");
  const legend = legendItems(data);
  const side = data.legend === "r" || data.legend === "l" || data.legend === "tr";
  const slot = Math.min(
    w * 0.34,
    Math.max(
      74,
      ...legend.map((e) => Array.from(e.label).reduce((n, c) => n + (c.charCodeAt(0) > 255 ? 13 : 7), 29))
    )
  );
  const perRow = Math.max(1, Math.floor((w - 22) / slot));
  const cols = side ? 1 : perRow,
    rows = side ? Math.floor((h - 34) / 21) : Math.min(2, Math.ceil(legend.length / perRow));
  const lw = side ? slot + 9 : 0,
    lh = !side && data.legend ? rows * 21 : 0;
  const header = data.title ? 31 : 3;
  const plot = { data, width: w - 16 - lw, height: h - header - lh - 10 };
  const legendLeft = side
    ? data.legend === "l"
      ? 10
      : w - lw + 2
    : (w - Math.min(cols, legend.length) * slot) / 2;
  const legendTop = side
    ? header + (h - header - Math.min(rows, legend.length) * 21) / 2
    : data.legend === "t"
      ? header
      : h - lh - 6;
  return (
    <svg
      className="zc-office-chart"
      role="img"
      aria-label={title}
      viewBox={"0 0 " + w + " " + h}
      preserveAspectRatio="none"
    >
      <title>{title}</title>
      <desc>
        {data.series
          .map(
            (s) =>
              s.name +
              " " +
              s.points
                .map((p) =>
                  s.kind === "bubble"
                    ? [p.x, p.value, p.size].join(" ")
                    : (s.kind === "scatter" ? p.x : data.categories[p.i]) + " " + p.value
                )
                .join(", ")
          )
          .join(". ")}
      </desc>
      <rect width={w} height={h} fill="white" stroke="#dbe2ec" strokeWidth="1.8" />
      {data.title && (
        <text fontSize="15" fontWeight="600" x={w / 2} y="22" textAnchor="middle" fill="#263850">
          {truncate(data.title, (w - 30) * 0.76)}
        </text>
      )}
      <g
        transform={
          "translate(" +
          (8 + (data.legend === "l" ? lw : 0)) +
          " " +
          (header + (data.legend === "t" ? lh : 0)) +
          ")"
        }
      >
        {data.view ? (
          radial ? (
            <DepthPie {...plot} />
          ) : (
            <DepthPlot {...plot} />
          )
        ) : radial ? (
          <RadialPlot {...plot} />
        ) : (
          <CartesianPlot {...plot} />
        )}
      </g>
      {data.legend && (
        <g fontSize="11.5" fill="#34465a">
          {legend.slice(0, cols * rows).map(({ label, color, line }, i) => (
            <g
              key={i}
              transform={
                "translate(" +
                (legendLeft + (i % cols) * slot) +
                " " +
                (legendTop + Math.floor(i / cols) * 21) +
                ")"
              }
            >
              {data.series[i]?.kind === "bubble" ? (
                <circle cx={6} cy={10} r={5} fill={color} />
              ) : line ? (
                <>
                  {data.series[i].connector && <rect x="0" y="9" width="12" height="2" fill={color} rx="1" />}
                  <ChartMarker
                    x={6}
                    y={10}
                    r={3}
                    color={color}
                    {...data.series[i].markerPaint}
                    symbol={data.series[i].marker}
                  />
                </>
              ) : (
                <rect x="0" y="5" width="12" height="10" fill={color} rx="1" />
              )}
              <text x="17" y="14">
                {truncate(label, slot - 25)}
              </text>
            </g>
          ))}
        </g>
      )}
    </svg>
  );
}
