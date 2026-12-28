import type { OfficeNode } from "../../../../types/fileWorkspace";

export type Position = { x: number; y: number };
type Branch = {
  index: number;
  x: number;
  y: number;
  w: number;
  h: number;
  below: Branch[];
  hanging: boolean;
  assistants: Branch[];
};

// Layout of an uncached organization chart in node slots. Reserve each whole
// subtree before placing cousins. Leaf reports can hang from a shared stem.
export function smartTree(
  items: OfficeNode[],
  roots: number[],
  children: number[][],
  horizontal: boolean,
  organization = true
) {
  function measure(index: number, depth: number): Branch {
    const branch = items[index].a?.dir;
    const reports: Branch[] = [],
      assistants: Branch[] = [];
    for (const i of children[index]) {
      const target = items[i].a?.type === "assistant" ? assistants : reports;
      target.push(measure(i, depth + 1));
    }
    const hanging =
      organization &&
      !horizontal &&
      (branch === "l" ||
        branch === "r" ||
        branch === "hang" ||
        (!branch &&
          depth > 0 &&
          assistants.length === 0 &&
          reports.length > 1 &&
          reports.every((c) => c.h === 1)));
    const node: Branch = { index, x: 0, y: 0, w: 1, h: 1, below: reports, hanging, assistants };
    for (const a of assistants) {
      a.y = node.h;
      node.h += a.h;
      node.w = Math.max(node.w, a.w + 1);
    }
    const top = node.h;
    let x = 0;
    for (const c of reports) {
      c.y = hanging ? node.h : top;
      c.x = hanging ? (branch === "l" ? 0 : 0.34) : x;
      node.w = Math.max(node.w, c.x + c.w, hanging ? c.w + 0.34 : 1);
      node.h = Math.max(node.h, c.y + c.h);
      x += c.w;
    }
    if (hanging && branch !== "l") assistants.forEach((c) => (c.x = 0.34));
    if (!hanging) reports.forEach((c) => (c.x += (node.w - x) / 2));
    return node;
  }
  const trees = roots.map((i) => measure(i, 0));
  const points: Position[] = [];
  const spans: number[] = [];
  const edges: { from: number; to: number; side: boolean }[] = [];
  function place(node: Branch, x: number, y: number) {
    const { index, below, assistants, hanging, w } = node;
    const mid = hanging ? (items[index].a?.dir === "l" ? w - 0.5 : 0.5) : w / 2;
    spans[index] = w;
    points[index] = { x: x + mid, y: y + 0.5 };
    for (const c of [...assistants, ...below]) {
      place(c, x + c.x, y + c.y);
      edges.push({ from: index, to: c.index, side: hanging || assistants.includes(c) });
    }
  }
  let span = 0;
  for (const root of trees) {
    place(root, span, 0);
    span += root.w;
  }
  return { points, edges, spans, span, depth: Math.max(...trees.map((t) => t.h)) };
}
