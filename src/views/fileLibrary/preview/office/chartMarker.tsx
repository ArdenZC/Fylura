interface MarkerProps {
  x: number;
  y: number;
  r: number;
  color: string;
  symbol: string;
  fill?: string;
  stroke?: string;
  strokeWidth?: number;
  tip?: string;
}

export function ChartMarker({ x, y, r, color, symbol, tip, fill, stroke, strokeWidth }: MarkerProps) {
  const title = tip && <title>{tip}</title>;
  if (symbol === "none")
    return tip ? (
      <rect x={x - 4} y={y - 4} width={8} height={8} fill="transparent">
        {title}
      </rect>
    ) : null;
  const paint = {
    fill: fill ?? color,
    stroke: stroke ?? (fill === "none" ? color : tip ? "white" : "none"),
    strokeWidth: strokeWidth ?? (r > 2 || stroke ? 1 : 0),
  };
  switch (symbol) {
    case "square":
    case "diamond":
      return (
        <rect
          {...paint}
          x={x - r}
          y={y - r}
          width={2 * r}
          height={2 * r}
          transform={symbol === "diamond" ? "rotate(45 " + x + " " + y + ")" : undefined}
        >
          {title}
        </rect>
      );
    case "triangle":
      return (
        <polygon {...paint} points={[x, y - r, x + r, y + r, x - r, y + r].join(" ")}>
          {title}
        </polygon>
      );
    case "plus":
    case "x":
    case "star":
    case "dot":
    case "dash":
      return (
        <path
          d={
            "M-1 0H1" +
            (symbol === "dot" || symbol === "dash" ? "" : "M0 -1V1") +
            (symbol === "star" ? "M-.7 -.7L.7 .7M-.7 .7L.7 -.7" : "")
          }
          transform={
            "translate(" + x + " " + y + ") scale(" + r + ")" + (symbol === "x" ? " rotate(45)" : "")
          }
          stroke={stroke && stroke !== "none" ? stroke : (fill ?? color)}
          strokeWidth={strokeWidth === undefined ? 0.39 : strokeWidth / Math.max(0.5, r)}
          fill="none"
        >
          {title}
        </path>
      );
    default:
      return (
        <circle {...paint} cx={x} cy={y} r={r}>
          {title}
        </circle>
      );
  }
}
