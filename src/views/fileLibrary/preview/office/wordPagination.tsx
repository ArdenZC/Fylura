import { cloneElement, isValidElement, type ReactNode } from "react";

interface TableProps {
  width: number | string;
  columns: ReactNode;
  rows: ReactNode[];
  repeat: number;
}
export function WordTable({ width, columns, rows, repeat }: TableProps) {
  return (
    <table style={{ width }}>
      {columns}
      {repeat > 0 && <thead>{rows.slice(0, repeat)}</thead>}
      <tbody>{rows.slice(repeat)}</tbody>
    </table>
  );
}

// The measurement uses unscaled CSS pixels, just like the page margins.
// Keep rows connected by a vertical merge on a single page, even if one
// indivisible group must extend below the nominal paper height.
export function paginateWordBlocks(body: HTMLElement, blocks: ReactNode[], available: number) {
  const items = Array.from(body.children) as HTMLElement[];
  if (items.length !== blocks.length) return [blocks];
  const pages: ReactNode[][] = [[]];
  let used = 0;
  const next = () => {
    if (pages.at(-1)!.length) pages.push([]);
    used = 0;
  };
  const gaps = items.map((element, i) =>
    items[i + 1] ? Math.max(0, items[i + 1].offsetTop - element.offsetTop - element.offsetHeight) : 0
  );
  // Measure each keep-with-next chain once, backwards. Oversized chains
  // may still split, but a fitting suffix (e.g. a heading and its text) stays together.
  const required = items.map((item) => item.offsetHeight);
  for (let i = items.length - 2; i >= 0; i--) {
    if (items[i].style.breakAfter === "avoid") required[i] += gaps[i] + required[i + 1];
  }
  for (const [i, element] of items.entries()) {
    const block = blocks[i];
    const gap = gaps[i];
    if (element.style.breakAfter === "avoid" && required[i] <= available + 1 && used + required[i] > available + 1)
      next();
    if (
      used + element.offsetHeight <= available + 1 ||
      !(element instanceof HTMLTableElement) ||
      !isValidElement<TableProps>(block) ||
      block.type !== WordTable ||
      block.props.rows.length !== element.rows.length
    ) {
      if (used + element.offsetHeight > available + 1) next();
      pages.at(-1)!.push(block);
      used += element.offsetHeight + gap;
      continue;
    }
    const { rows, repeat } = block.props;
    const measured = Array.from(element.rows);
    const header = measured.slice(0, repeat);
    const headerHeight = header.reduce((s, row) => s + row.offsetHeight, 0);
    // Skip repetition for large or malformed headers, not their original rows.
    const repeatable =
      repeat > 0 &&
      repeat < rows.length &&
      repeat <= 8 &&
      headerHeight <= available * 0.5 &&
      header.every((row, r) => Array.from(row.cells).every((c) => r + c.rowSpan <= repeat));
    const head = repeatable ? repeat : 0;
    // The table's outside border and paragraph spacing consume space even
    // when its rows are split. Count both on every fragment.
    const border = Math.max(0, element.offsetHeight - measured.reduce((s, row) => s + row.offsetHeight, 0));
    const overhead =
      (repeatable ? headerHeight : 0) + border + (parseFloat(getComputedStyle(element).marginBottom) || 0);
    const headerNodes = header.reduce((sum, row) => sum + row.getElementsByTagName("*").length, 0);
    let first = head,
      content = 0,
      copies = 0;
    const add = (end: number) => {
      const include = !copies || copies * headerNodes < 8192;
      const chunk = rows.slice(first, end);
      const piece = include ? rows.slice(0, head).concat(chunk) : chunk;
      pages.at(-1)!.push(cloneElement(block, { key: i + "-" + first, rows: piece, repeat: include ? head : 0 }));
      used += content + border + (include && repeatable ? headerHeight : 0);
      first = end;
      content = 0;
      copies++;
    };
    let r = head;
    while (r < rows.length) {
      const start = r;
      let end = r + 1,
        h = 0;
      while (r < end && r < measured.length) {
        h += measured[r].offsetHeight;
        for (const cell of Array.from(measured[r].cells)) end = Math.max(end, r + cell.rowSpan);
        r++;
      }
      if (used + overhead + content + h > available + 1) {
        if (first < start) add(start);
        next();
      }
      content += h;
    }
    if (first < rows.length) add(rows.length);
    used += gap;
  }
  return pages;
}
