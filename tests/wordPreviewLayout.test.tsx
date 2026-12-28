// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it } from "vitest";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import { makeTranslator } from "../src/i18n";
import type { OfficeNode as N } from "../src/types/fileWorkspace";
import { OfficeReadingView } from "../src/views/fileLibrary/preview/OfficeReadingView";
import { WordTable, paginateWordBlocks } from "../src/views/fileLibrary/preview/office/wordPagination";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
const t = makeTranslator("zh");
let container: HTMLDivElement;
let root: Root;
beforeEach(() => {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});
afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

function show(blocks: N[], styles: N[] = [], sourceVersion = "v1") {
  const layout = parseOfficeLayout({ pages: [{ k: "", c: blocks }], styles, incomplete: false });
  act(() =>
    root.render(
      <OfficeReadingView
        assets={{ previewId: "word", requestId: "read", sourceVersion }}
        selectable
        canZoom
        canSearch
        completeness="complete"
        zh
        t={t}
        format="docx"
        text="Fallback"
        layout={layout}
      />
    )
  );
}
const texts = (selector: string) => Array.from(container.querySelectorAll(selector), (el) => el.textContent);
const paragraph = (text: string, props: N[] = [], after: N[] = []): N => ({
  k: "p",
  c: [
    { k: "pPr", c: props },
    { k: "r", c: [{ k: "t", t: text }, ...after] },
  ],
});

it("uses first, even and inherited headers with live page fields, clearing the picker on document changes", () => {
  const refs = ["first", "even", "default"].flatMap((type) => [
    { k: "headerReference", a: { id: type, type } },
    { k: "footerReference", a: { id: "f", type } },
  ]);
  const section = { k: "sectPr", c: [{ k: "titlePg" }, ...refs] };
  const headers = ["first", "even", "default"].map((id) => ({ k: "header", a: { id }, c: [paragraph(id)] }));
  const footer = {
    k: "footer",
    a: { id: "f" },
    c: [paragraph("", [], [{ k: "pageNumber" }, { k: "t", t: "/" }, { k: "pageCount" }])],
  };
  show([
    paragraph("A"),
    paragraph("B", [{ k: "pageBreakBefore" }, section]),
    paragraph("C"),
    { k: "sectPr" },
    { k: "evenAndOddHeaders" },
    ...headers,
    footer,
  ]);
  expect(texts(".zc-word-header")).toEqual(["first", "even", "default"]);
  expect(texts(".zc-word-footer")).toEqual(["1/3", "2/3", "3/3"]);
  expect(texts(".zc-office-pages option")).toEqual(["1 / 3", "2 / 3", "3 / 3"]);
  expect(container.querySelector(".zc-office-pages select")?.getAttribute("aria-label")).toBe("第 1 / 3 页");
  show([paragraph("另一个文档")], [], "v2");
  expect(texts(".zc-word-body")).toEqual(["另一个文档"]);
  expect(container.querySelector(".zc-office-pages")).toBeNull();
  expect(container.querySelector(".zc-word-header")).toBeNull();
});

it("keeps a selected page when the last two pages fit together until the reader scrolls", async () => {
  show(["1", "2", "3", "4"].map((n) => paragraph(n, [{ k: "pageBreakBefore" }])));
  const box = container.querySelector<HTMLElement>(".zc-office-page")!;
  let top = 0;
  Object.defineProperties(box, {
    scrollHeight: { value: 1000 },
    clientHeight: { value: 500 },
    scrollTop: {
      get: () => top,
      set: (y: number) => {
        top = Math.max(0, Math.min(y, 500));
      },
    },
  });
  container.querySelectorAll(".zc-word-page").forEach((el, i) => {
    el.getBoundingClientRect = () => new DOMRect(0, i * 250 - top + 6, 200, 250);
  });
  const picker = container.querySelector("select")!;
  const scroll = () =>
    act(async () => {
      box.dispatchEvent(new Event("scroll"));
      await new Promise(requestAnimationFrame);
    });
  act(() => {
    picker.value = "2";
    picker.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await scroll();
  expect(top).toBe(500);
  expect(picker.value).toBe("2");
  box.scrollTop = 250;
  await scroll();
  expect(picker.value).toBe("1");
});

it("counts one numbered item across a break and supports nested list formats, inheritance and cancellation", () => {
  const list = (id: string, lvl: string): N => ({
    k: "numPr",
    c: [
      { k: "numId", a: { val: id } },
      { k: "ilvl", a: { val: lvl } },
    ],
  });
  const style = { k: "pStyle", a: { val: "Item" } };
  const styles: N[] = [
    { k: "numberLevel", a: { id: "9", lvl: "0", type: "upperRoman", start: "3", val: "%1." } },
    { k: "numberLevel", a: { id: "9", lvl: "1", type: "lowerLetter", start: "1", val: "%1.%2)" } },
    { k: "style", a: { styleId: "Item" }, c: [{ k: "basedOn", a: { val: "Base" } }] },
    { k: "style", a: { styleId: "Base" }, c: [{ k: "pPr", c: [list("9", "0")] }] },
  ];
  show(
    [
      paragraph(
        "前半",
        [style],
        [
          { k: "br", a: { type: "page" } },
          { k: "t", t: "后半" },
        ]
      ),
      paragraph("一", [list("9", "1")]),
      paragraph("二", [list("9", "1")]),
      paragraph("取消", [style, list("0", "0")]),
      paragraph("下一项", [style]),
      paragraph("重置", [list("9", "1")]),
    ],
    styles
  );
  expect(texts(".zc-word-marker")).toEqual(["III.", "III.a)", "III.b)", "IV.", "IV.a)"]);
  expect(texts(".zc-word-body")).toEqual(["III.前半", "后半III.a)一III.b)二取消IV.下一项IV.a)重置"]);
});

it("preserves merged grid spans, vertical alignment and orphaned continuation contents", () => {
  const cell = (text: string, props: N[] = []): N => ({ k: "tc", c: [{ k: "tcPr", c: props }, paragraph(text)] });
  const span = { k: "gridSpan", a: { val: "2" } };
  show([
    {
      k: "tbl",
      c: [
        {
          k: "tr",
          c: [
            cell("组", [span, { k: "vMerge", a: { val: "restart" } }, { k: "vAlign", a: { val: "center" } }]),
            cell("a"),
          ],
        },
        { k: "tr", c: [cell("", [span, { k: "vMerge" }]), cell("b")] },
        { k: "tr", c: [cell("未合并", [{ k: "vMerge" }]), cell("c")] },
      ],
    },
  ]);
  expect(texts("td")).toEqual(["组", "a", "b", "未合并", "c"]);
  const first = container.querySelector("td")!;
  expect([first.rowSpan, first.colSpan, first.style.verticalAlign]).toEqual([2, 2, "middle"]);
});

it("splits a measured table only between merged groups, repeating the declared header", () => {
  const rows = [
    <tr key="h">
      <td>Title</td>
    </tr>,
    ...["a", "b", "c", "d"].map((s, i) => (
      <tr key={s}>
        {i % 2 === 0 && <td rowSpan={2}>Group</td>}
        <td>{s}</td>
      </tr>
    )),
  ];
  const table = <WordTable key="t" width="100%" columns={null} rows={rows} repeat={1} />;
  act(() => root.render(table));
  const height = (el: Element, value: number) =>
    Object.defineProperty(el, "offsetHeight", { value, configurable: true });
  height(container, 100);
  height(container.querySelector("table")!, 100);
  for (const row of Array.from(container.querySelectorAll("tr"))) height(row, 20);
  const pages = paginateWordBlocks(container, [table], 68);
  expect(pages).toHaveLength(2);
  act(() =>
    root.render(
      <>
        {pages.map((page, i) => (
          <div key={i}>{page}</div>
        ))}
      </>
    )
  );
  expect(texts("thead")).toEqual(["Title", "Title"]);
  expect(texts("tbody")).toEqual(["Groupab", "Groupcd"]);
});

it("rejects field instructions and package link targets outside the preview vocabulary", () => {
  expect(() => show([{ k: "instrText", t: "INCLUDETEXT" }])).toThrow("preview_office_layout_invalid");
  expect(() => show([{ k: "headerReference", a: { Target: "external" } }])).toThrow(
    "preview_office_layout_invalid"
  );
});
