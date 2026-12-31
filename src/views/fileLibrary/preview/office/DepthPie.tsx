import { formatValue } from "./chartModel";
import { type PlotProps, truncate } from "./CartesianPlot";
import { fmt, shadeColor } from "./chartProjection";
import { num } from "./parts";

const tau = Math.PI * 2;
export function DepthPie({ data, width, height }: PlotProps) {
  const s = data.series[0],
    view = data.view;
  const sum = s.points.reduce((total, p) => total + Math.abs(p.value), 0);
  if (!sum) return null;
  const tilt = Math.sin((num(view?.rotX, 30, 0, 90) * Math.PI) / 180);
  const depth = ((1 - tilt * tilt) ** 0.5 * num(view?.depthPercent, 100, 20, 2000)) / 400;
  const expand = 1 + Math.max(...s.points.map((p) => p.explosion));
  const r = Math.min((width - 8) / (2 * expand), (height - 6) / (2 * expand * tilt + depth));
  const ry = r * tilt,
    h = r * depth;
  let angle = (num(view?.rotY, 0, 0, 360) / 360) * tau - Math.PI / 2;
  const slices = s.points
    .filter((p) => p.value !== 0)
    .map((p) => {
      const share = Math.abs(p.value) / sum;
      const a = angle;
      angle += share * tau;
      const b = Math.min(angle, a + tau - 0.000001),
        mid = (a + b) / 2;
      const value = formatValue(p.value, s.src.a?.formatCode),
        percent = formatValue(share, "0%");
      const category = data.categories[p.i];
      const text =
        s.plot.a?.labels === "showPercent" ? percent : s.plot.a?.labels === "showCatName" ? category : value;
      const point = (v: number, y = 0) => fmt(r * Math.cos(v)) + " " + fmt(ry * Math.sin(v) + y);
      const arc = (from: number, to: number, y = 0) =>
        "A" +
        fmt(r) +
        " " +
        fmt(ry) +
        " 0 " +
        (Math.abs(to - from) > Math.PI ? 1 : 0) +
        " " +
        (to > from ? 1 : 0) +
        " " +
        point(to, y);
      const sides = [];
      // Clip the curved wall to the visible half, even across the first slice.
      for (let k = Math.floor(a / tau); k <= Math.floor(b / tau); k++) {
        const from = Math.max(a, k * tau),
          to = Math.min(b, k * tau + Math.PI);
        if (from >= to) continue;
        sides.push("M" + point(from) + arc(from, to) + "L" + point(to, h) + arc(to, from, h) + "Z");
      }
      const top = "M0 0L" + point(a) + arc(a, b) + "Z";
      const cut = (at: number) => "M0 0L" + point(at) + "L" + point(at, h) + "L0 " + h + "Z";
      const transform =
        "translate(" +
        fmt(p.explosion * r * Math.cos(mid)) +
        " " +
        fmt(p.explosion * ry * Math.sin(mid)) +
        ")";
      return {
        p,
        mid,
        share,
        top,
        sides,
        transform,
        text,
        cut: cut(a) + cut(b),
        tip: category + " · " + value + " · " + percent,
      };
    })
    .sort((a, b) => Math.sin(a.mid) - Math.sin(b.mid));
  return (
    <g
      data-chart-series="pie"
      data-chart-depth="1"
      transform={"translate(" + width / 2 + " " + (height - h) / 2 + ")"}
    >
      {slices.map(({ p, transform, sides, cut, tip }) => (
        <g key={p.i} transform={transform}>
          {p.explosion > 0 && <path fill={shadeColor(p.color, -0.38)} d={cut} />}
          <path d={sides.join("")} fill={shadeColor(p.color, -0.26)}>
            <title>{tip}</title>
          </path>
        </g>
      ))}
      {slices.map(({ p, transform, top, tip }) => (
        <path key={p.i} fill={p.color} stroke="#fff" strokeWidth=".8" d={top} transform={transform}>
          <title>{tip}</title>
        </path>
      ))}
      {s.plot.a?.labels &&
        slices
          .filter((x) => x.share > 0.055 && ry > 14)
          .map(({ p, transform, mid, text }) => (
            <text
              key={p.i}
              transform={transform}
              x={r * 0.63 * Math.cos(mid)}
              y={ry * 0.63 * Math.sin(mid) + 3.5}
              textAnchor="middle"
              stroke="#fff"
              strokeWidth="2.5"
              paintOrder="stroke"
              fill="#122945"
              fontSize="11"
            >
              {truncate(text, r * 0.7)}
            </text>
          ))}
    </g>
  );
}
