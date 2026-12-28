import { useId, type CSSProperties } from "react";
import type { OfficeNode } from "../../../../types/fileWorkspace";

export function VectorPicture({ vector, style }: { vector: OfficeNode; style: CSSProperties }) {
  // A repeated slide icon must never pick up another picture's gradient.
  const prefix = "office-" + useId().replace(/[^a-zA-Z0-9_-]/g, "") + "-";
  const { a, c = [] } = vector;
  if (!a) return null;
  const first = c.findIndex((v) => v.k === "vectorPath");
  return (
    <svg
      aria-hidden="true"
      viewBox={[a.x, a.y, a.w, a.h].map(Number).join(" ")}
      preserveAspectRatio="none"
      style={style}
    >
      {first > 0 && (
        <defs>
          {c.slice(0, first).map((gradient, i) => {
            const g = gradient.a!;
            const stops = gradient.c?.map(({ a: stop }, j) => (
              <stop key={j} offset={Number(stop?.offset)} stopColor={stop?.color} stopOpacity={Number(stop?.opacity)} />
            ));
            return gradient.k === "vectorRadial" ? (
              <radialGradient
                key={i}
                id={prefix + i}
                gradientUnits="userSpaceOnUse"
                cx={+g.cx}
                cy={+g.cy}
                r={+g.r}
              >
                {stops}
              </radialGradient>
            ) : (
              <linearGradient
                key={i}
                id={prefix + i}
                gradientUnits="userSpaceOnUse"
                x1={+g.x1}
                y1={+g.y1}
                x2={+g.x2}
                y2={+g.y2}
              >
                {stops}
              </linearGradient>
            );
          })}
        </defs>
      )}
      {c.slice(first).map(({ a: paint, t }, i) => (
        <path
          key={i}
          d={t}
          stroke={paint?.stroke}
          strokeWidth={Number(paint?.width)}
          opacity={Number(paint?.opacity ?? 1)}
          fill={paint?.gradient === undefined ? paint?.fill : "url(#" + prefix + Number(paint.gradient) + ")"}
          fillRule={paint?.type === "even" ? "evenodd" : "nonzero"}
        />
      ))}
    </svg>
  );
}
