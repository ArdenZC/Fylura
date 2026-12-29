// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import { ImageMarkup } from "../src/views/fileLibrary/preview/ImageMarkup";
import * as imagePaint from "../src/views/fileLibrary/preview/imageEdits";
import { parseOfficeLayout } from "../src/api/previewOfficeWire";
import type { OfficeNode as N } from "../src/types/fileWorkspace";
import { Sheet } from "../src/views/fileLibrary/preview/office/Sheet";
import { Slide } from "../src/views/fileLibrary/preview/office/Slide";
import { cellText } from "../src/views/fileLibrary/preview/office/sheetFormats";
import { exportGeometry, type ImageEdit, type ImageMark } from "../src/views/fileLibrary/preview/imageEdits";
import {
  centeredCrop,
  moveMark,
  projectMark,
  ratioCrop,
  selectMark,
} from "../src/views/fileLibrary/preview/imageSelection";
import { useImageHistory } from "../src/views/fileLibrary/preview/useImageHistory";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const node = (k: string, a?: N["a"], c?: N[]): N => ({ k, a, c });
const content = (text: string) => node("txBody", {}, [node("p", {}, [node("r", {}, [{ k: "t", t: text }])])]);
function layout(c: N[], styles: N[] = []) {
  const parsed = parseOfficeLayout({ pages: [{ k: "", c }], styles, incomplete: false });
  return { page: parsed.pages[0], styles: parsed.styles, fallback: "Plain text" };
}

it("keeps visible Excel addresses, theme styles and in-cell lines across hidden rows and columns", () => {
  const data = layout(
    [
      node("sheetView", { showGridLines: "0" }, [node("pane", { state: "frozen", xSplit: "1", ySplit: "1" })]),
      node("col", { min: "2", max: "2", hidden: "1" }),
      node("row", { r: "1", ht: "30" }, [
        node("c", { r: "A1", s: "1", t: "inlineStr" }),
        node("c", { r: "C1", s: "2" }),
      ]),
      node("row", { r: "2", hidden: "1" }),
      node("mergeCell", { ref: "A3:C3" }),
    ],
    [
      node("themeColor", { type: "accent1", val: "224466" }),
      node("fills", {}, [
        node("fill", {}, [node("patternFill", { patternType: "solid" }, [node("fgColor", { theme: "4" })])]),
      ]),
      node("borders", {}, [
        node("border", {}, [node("bottom", { style: "mediumDashed" }, [node("color", { indexed: "2" })])]),
      ]),
      node("cellXfs", {}, [
        node("xf"),
        node("xf", { borderId: "0", fillId: "0" }, [
          node("alignment", { vertical: "center", indent: "1", wrapText: "1" }),
        ]),
        node("xf", { numFmtId: "10" }),
      ]),
    ]
  );
  act(() =>
    root.render(
      <Sheet {...data} lines={["A1\t费用\u2028清单", "B1\tHidden", "A2\tHidden", "C1\t1.31", "A3\t总计"]} />
    )
  );
  const cells = Array.from(host.querySelectorAll("td"));
  expect(host.querySelector("table")?.dataset.gridLines).toBe("false");
  expect(cells.map((e) => e.textContent)).toEqual(["费用\n清单", "131.00%", "总计"]);
  expect(cells[2].colSpan).toBe(2);
  expect(host.querySelector("tbody tr")?.hasAttribute("data-frozen")).toBe(true);
  expect(cells[0].dataset.col).toBe("0");
  expect(cells[0].style.backgroundColor).toMatch(/#224466|rgb\(34, 68, 102\)/);
  expect(cells[0].style.whiteSpace).toBe("pre-wrap");
  expect(cells[0].style.verticalAlign).toBe("middle");
  expect(cells[0].style.borderBottom).toContain("dashed");
  expect(cells[1].style.textAlign).toBe("right");
});

it("shares grid defaults without applying a merged edge or numeric alignment to the next cell", () => {
  const data = layout([
    node("row", { r: "1" }, [node("c", { r: "B1", s: "1" })]),
    node("mergeCell", { ref: "A1:B1" }),
  ], [
    node("borders", {}, [node("border"), node("border", {}, [node("right", { style: "dashed" })])]),
    node("cellXfs", {}, [node("xf"), node("xf", { borderId: "1" })]),
  ]);
  act(() => root.render(<Sheet {...data} lines={["A1\t21", "C1\t34", "D1\tNote"]} />));
  const [merged, number, label] = host.querySelectorAll("td");
  expect(host.querySelector("table")?.dataset.gridLines).toBe("true");
  expect(merged.colSpan).toBe(2);
  expect(merged.style.borderRight).toContain("dashed");
  expect(number.style.borderRight).toBe("");
  expect(number.style.textAlign).toBe("right");
  expect(label.style.textAlign).toBe("left");
});

it("shows populated Excel cells even under conflicting merges and bounds sparse worksheets", () => {
  const data = layout([node("mergeCell", { ref: "A1:C1" })]);
  act(() => root.render(<Sheet {...data} lines={["A1\t甲", "C1\t乙"]} />));
  expect(host.textContent).toContain("甲乙");
  act(() => root.render(<Sheet {...data} lines={["BA3000\tout"]} />));
  expect(host.textContent).toBe("Plain text");
});

it("attaches all bounded rows as searchable text and keeps frozen styles out of following cells", () => {
  const data = layout([
    node("sheetView", {}, [node("pane", { state: "frozen", xSplit: "1", ySplit: "1" })]),
    node("row", { r: "2", hidden: "1" }),
    node("mergeCell", { ref: "B1:C3" }),
  ]);
  const lines = ["A1\t<img src=bad onerror=alert(1)>", "B1\tHeading", "A2\tHidden", "F1000\tLast"];
  act(() => root.render(<Sheet {...data} lines={lines} />));
  expect(host.querySelectorAll("tbody tr")).toHaveLength(999);
  expect(host.querySelector('th[scope="row"]')?.textContent).toBe("1");
  expect(host.querySelector("tbody tr:last-child td:last-child")?.textContent).toBe("Last");
  expect(host.querySelector("td")?.textContent).toBe("<img src=bad onerror=alert(1)>");
  expect(host.querySelector("img")).toBeNull();
  expect(host.querySelector("td[rowspan]")?.getAttribute("rowspan")).toBe("2");
  expect(host.querySelectorAll("td[data-col]")).toHaveLength(999);
  expect(host.textContent).not.toContain("Hidden");
  act(() => root.render(<Sheet {...layout([node("row")])} lines={["A1\tNew"]} />));
  expect(host.querySelectorAll("tbody td")).toHaveLength(1);
  expect(host.querySelector("td[data-col]")).toBeNull();
  expect(host.textContent).not.toContain("Last");
});

it("formats cached figures, elapsed hours and dates without interpreting literals or formulas", () => {
  expect(cellText("-1234.5", "n", '"¥"#,##0.00;[Red]("¥"#,##0.00)', false)).toBe("(¥1,234.50)");
  expect(cellText("1.5", "n", "[h]:mm:ss", false)).toBe("36:00:00");
  expect(cellText("0.75", "n", "h:mm AM/PM", false)).toBe("6:00 PM");
  expect(cellText("45627", undefined, 'yyyy"年"m"月"d"日"', false)).toBe("2024年12月1日");
  expect(cellText("0", "n", "yyyy-mm-dd", true)).toBe("1904-01-01");
  expect(cellText("0012", "s", "0%", false)).toBe("0012");
  expect(cellText("=A1*2", "n", "0%", false)).toBe("=A1*2");
});

it("resolves shared PowerPoint placeholders, preserving inherited extent on an unmodified axis", () => {
  const ph = node("ph", { idx: "3", type: "body" });
  const props = node("spPr", {}, [
    node("xfrm", {}, [node("off", { x: "952500", y: "381000" }), node("ext", { cx: "3810000", cy: "1905000" })]),
  ]);
  const data = layout(
    [
      node("layout", { id: "1" }),
      node("sp", {}, [
        node("ph", { idx: "3" }),
        node("spPr", {}, [node("xfrm", {}, [node("ext", { cx: "0", cy: "952500" })])]),
        content("目标"),
      ]),
    ],
    [
      node("layout", { id: "1" }, [node("master", { id: "0" }), node("sp", {}, [ph, props, content("Example")])]),
      node("master", { id: "0" }, [
        node("themeColor", { type: "accent2", val: "ff0000" }),
        node("bodyStyle", {}, [
          node("lvl1pPr", { algn: "ctr" }, [
            node("buChar", { char: "•" }),
            node("defRPr", { sz: "2100" }, [node("solidFill", {}, [node("schemeClr", { val: "accent2" })])]),
          ]),
        ]),
      ]),
    ]
  );
  act(() => root.render(<Slide {...data} />));
  const shape = host.querySelector<HTMLElement>(".zc-slide-text")!;
  const paragraph = shape.querySelector("p")!;
  expect([shape.style.left, shape.style.top, shape.style.width, shape.style.height]).toEqual([
    "100px",
    "40px",
    "400px",
    "100px",
  ]);
  expect([paragraph.style.fontSize, paragraph.style.textAlign]).toEqual(["28px", "center"]);
  expect(paragraph.style.color).toMatch(/#ff0000|rgb\(255, 0, 0\)/);
  expect(host.textContent).toBe("•目标");
});

it("maps group coordinates and ellipse geometry and skips merged table continuations", () => {
  const data = layout([
    node("grpSp", {}, [
      node("grpSpPr", {}, [
        node("xfrm", { rot: "900000" }, [
          node("ext", { cx: "1905000", cy: "952500" }),
          node("chOff", { x: "95250", y: "190500" }),
          node("chExt", { cx: "952500", cy: "952500" }),
        ]),
      ]),
      node("sp", {}, [
        node("spPr", {}, [
          node("xfrm", {}, [
            node("off", { x: "190500", y: "285750" }),
            node("ext", { cx: "381000", cy: "285750" }),
          ]),
          node("prstGeom", { prst: "ellipse" }),
        ]),
        content("组"),
      ]),
    ]),
    node("graphicFrame", {}, [
      node("tbl", {}, [
        node("tblGrid", {}, [node("gridCol", { w: "952500" }), node("gridCol", { w: "952500" })]),
        node("tr", { h: "381000" }, [
          node("tc", { gridSpan: "2" }, [content("合并")]),
          node("tc", { hMerge: "1" }, [content("skip")]),
        ]),
      ]),
    ]),
  ]);
  act(() => root.render(<Slide {...data} />));
  const group = host.querySelector<HTMLElement>(".zc-slide-item")!;
  expect(group.style.transform).toContain("rotate(15deg)");
  // Child geometry is mapped before painting. The origin (10,20) and
  // scale (2,1) map (20,30,40,30) to (20,10,80,30) without scaling fonts.
  const ellipse = (group.firstElementChild as HTMLElement).style;
  expect([ellipse.left, ellipse.top, ellipse.width, ellipse.height]).toEqual(["20px", "10px", "80px", "30px"]);
  expect(host.querySelector<HTMLElement>(".zc-slide-text")?.style.borderRadius).toBe("50%");
  expect(host.querySelector("td")?.colSpan).toBe(2);
  expect(host.textContent).toBe("组合并");
});

const arrow: ImageMark = {
  kind: "arrow",
  color: "#f65032",
  label: "",
  points: [
    { x: 10, y: 20 },
    { x: 50, y: 20 },
  ],
};
const original = { width: 100, height: 80 };
it("hit-tests topmost annotations and moves a mark through a later rotation and crop", () => {
  const edits: ImageEdit[] = [arrow, { kind: "rotate" }, { kind: "crop", x: 10, y: 4, width: 65, height: 80 }];
  const selection = selectMark(edits, original, null, { x: 50, y: 30 }, 1)!;
  expect(selection.points).toEqual([
    { x: 50, y: 6 },
    { x: 50, y: 46 },
  ]);
  expect(selectMark(edits, original, null, { x: 33, y: 30 }, 1)).toBeUndefined();
  const moved = moveMark(selection, { x: 3, y: 2 });
  expect(moved.points).toEqual([
    { x: 12, y: 17 },
    { x: 52, y: 17 },
  ]);
  expect(arrow.points[0]).toEqual({ x: 10, y: 20 });
  const box: ImageMark = {
    ...arrow,
    kind: "box",
    points: [
      { x: 20, y: 20 },
      { x: 60, y: 40 },
    ],
  };
  expect(selectMark([...edits, box], original, null, { x: 50, y: 30 }, 1)?.index).toBe(3);
  expect(projectMark([moved, ...edits.slice(1)], 0, original, null)?.box).toMatchObject({
    x: 53,
    y: 8,
    width: 0,
    height: 40,
  });
  expect(moveMark(selection, { x: 500, y: -900 }).points[0]).toEqual({ x: 4, y: 5 });
});

it("clamps aspect crops at the image boundary and exports original coordinates", () => {
  const size = { width: 960, height: 720 };
  const crop = centeredCrop({ x: 0, y: 0, ...size }, 16 / 9);
  expect(crop).toEqual({ kind: "crop", x: 0, y: 90, width: 960, height: 540 });
  expect(ratioCrop({ x: 320, y: 480 }, { x: 1, y: 10 }, size, 4 / 3)).toMatchObject({
    x: 0,
    y: 240,
    width: 320,
    height: 240,
  });
  expect(exportGeometry(size, [3840, 2880], [arrow, crop])).toEqual({ turns: 0, crop: [0, 360, 3840, 2160] });
});

it("can undo deletion, coalesce a label edit, redo and start a different edit branch", () => {
  let history!: ReturnType<typeof useImageHistory>;
  function Editor() {
    history = useImageHistory(false);
    return null;
  }
  act(() => root.render(<Editor />));
  act(() => history.record([arrow]));
  act(() => history.record([]));
  act(() => history.go(false));
  expect(history.edits[0]).toBe(arrow);
  act(() => history.go(true));
  expect(history.edits).toEqual([]);
  act(() => history.go(false));
  const label: ImageMark = { ...arrow, kind: "text", label: "初" };
  act(() => history.record([label], "text"));
  act(() => history.record([{ ...label, label: "初稿" }], "text"));
  expect(history.canRedo).toBe(false);
  act(() => history.go(false));
  expect(history.edits[0]).toBe(arrow);
  act(() => history.go(true));
  expect(history.edits[0]).toMatchObject({ label: "初稿" });
});
it("keeps focus and undo with the canvas when deleting a selection removes the active toolbar button", () => {
  const t = makeTranslator("zh");
  const img = document.createElement("img");
  Object.defineProperties(img, { naturalWidth: { value: 640 }, naturalHeight: { value: 480 } });
  const paint = vi.spyOn(imagePaint, "paintEdits").mockImplementation(() => {});
  const context = vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  try {
    act(() => root.render(<ImageMarkup image={img} close={() => {}} initialTool="arrow" t={t} />));
    const canvas = document.querySelector<HTMLCanvasElement>(".zc-image-editor canvas[tabindex]")!;
    const key = (key: string, ctrlKey = false) =>
      act(() => {
        document.activeElement!.dispatchEvent(
          new KeyboardEvent("keydown", { key, ctrlKey, bubbles: true, cancelable: true })
        );
      });
    canvas.focus();
    key(" ");
    key("ArrowRight");
    key(" ");
    key("v");
    const remove = document.querySelector<HTMLButtonElement>(
      'button[aria-label="' + t("previewMarkRemove") + '"]'
    )!;
    remove.focus();
    key("Delete");
    expect(remove.isConnected).toBe(false);
    expect(document.activeElement).toBe(canvas);
    expect(paint.mock.calls.at(-1)?.[2]).toEqual([]);
    key("z", true);
    expect(paint.mock.calls.at(-1)?.[2]).toMatchObject([
      {
        kind: "arrow",
        points: [
          { x: 320, y: 240 },
          { x: 328, y: 240 },
        ],
      },
    ]);
    key("v");
    key("ArrowRight");
    expect(paint.mock.calls.at(-1)?.[2]).toMatchObject([
      {
        kind: "arrow",
        points: [
          { x: 321, y: 240 },
          { x: 329, y: 240 },
        ],
      },
    ]);
    key("c");
    act(() => {
      document
        .querySelector<HTMLButtonElement>(".zc-mark-group button[aria-pressed=false]:not([aria-label])")
        ?.click();
    });
    expect(document.querySelector(".zc-image-crop-box")).not.toBeNull();
    expect(document.querySelector(".zc-image-editor header > span")?.textContent).toBe("480 × 480");
    key("Enter");
    expect(paint.mock.calls.at(-1)?.[2]).toMatchObject([
      { kind: "arrow" },
      { kind: "crop", width: 480, height: 480 },
    ]);
  } finally {
    paint.mockRestore();
    context.mockRestore();
  }
});
