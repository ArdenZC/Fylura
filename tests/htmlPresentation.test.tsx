import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { makeTranslator } from "../src/i18n";
import { PageReader } from "../src/views/fileLibrary/preview/PageReader";
import { staticPage } from "../src/views/fileLibrary/preview/staticPage";

function render(source: string, partial = false) {
  return renderToStaticMarkup(
    <PageReader
      text={source}
      partial={partial}
      book={false}
      zh={false}
      t={makeTranslator("en")}
      canZoom
      canSearch
      selectable
    />
  );
}

it("reads a large offline deck in order without executing its reveal script or retaining the fixed stage", () => {
  const sheet = Array.from({ length: 910 }, (_, i) => ".unrelated" + i + " {display:flex;color:#224455}").join(
    "\n"
  );
  const pages = Array.from(
    { length: 25 },
    (_, i) =>
      '<section class="slide topic" data-index="' +
      i +
      '"><h2>Lesson ' +
      i +
      "</h2><div hidden>secret</div></section>"
  );
  const source =
    "<html><head><style>:root{--paper:#fbfcff;--ink:#123abc}" +
    sheet +
    "body {background:#202d36} #canvas{width:1600px;height:900px}.slide {display:none;background:var(--paper);flex-direction:column}" +
    ".slide.topic > h2 {color:var(--ink)} h2{color:#010101} @media print { .slide {display:none} h2{color:#bad} }" +
    '</style></head><body><div id="canvas">' +
    pages.join("") +
    '</div><nav class="nav">next slide</nav>' +
    "<script>showSlide(0)</script></body></html>";
  expect(source.length).toBeGreaterThan(32768);
  const page = staticPage(source);
  expect(page).toMatchObject({ partial: false, styleLimited: false, deckWidth: 1600, slideCount: 25 });
  const html = render(source);
  expect(html.match(/class="zc-static-slide"/g)).toHaveLength(25);
  expect(html).toContain("display:flex");
  expect(html).toContain("min-height:900px");
  expect(html).toContain("background-color:#fbfcff");
  expect(html).toContain("color:#123abc");
  expect(html.indexOf("Lesson 0")).toBeLessThan(html.indexOf("Lesson 24"));
  expect(html).not.toMatch(/secret|next slide|showSlide|#202d36|#bad|zc-page-bar.+role="status".+partial/i);
});

it("keeps CSS budgets separate from content truncation and preserves hidden elements outside the deck", () => {
  const source =
    "<style>.box{color:blue}" +
    " ".repeat(140000) +
    '</style><div class="box">End of article</div><section class="slide" style="display:none">private</section>';
  const page = staticPage(source);
  expect(page).toMatchObject({ partial: false, styleLimited: true, slideCount: 0 });
  const text = render(source);
  expect(text).toContain("End of article");
  expect(text).not.toContain("private");
  const warning = makeTranslator("en")("previewPartialContent");
  expect(text).not.toContain(warning);
  expect(render(source, true)).toContain(warning);
  expect(render("<div>".repeat(60))).toContain(warning);
});

const deck =
  '<main class="slides"><section><div data-demo="diagram"><div class="demovis"></div></div></section>' +
  "<section>Last page</section></main>";
it("rebuilds only inert diagrams and text from a bounded JSON frame table", () => {
  const data = {
    diagram: [
      {
        label: "Start",
        desc: "A -&gt; B",
        vis: '<div onclick="send()"><img src="https://invalid.local/"><b>Frame one</b></div>'
      },
      {
        label: "Next",
        desc: "A < B",
        vis: '<style>body{color:#ff1155}</style><iframe src="file:///"></iframe><i>Frame two</i>'
      }
    ]
  };
  const source = deck + "<script>const FRAMES=" + JSON.stringify(data) + ";run()</script>";
  const html = render(source);
  expect(html).toContain("Frame one");
  expect(html).toContain("Frame two");
  expect(html).toContain("A -&gt; B");
  expect(html).toContain("A &lt; B");
  expect(html).toContain("1 / 2");
  expect(html).not.toMatch(/send\(|<iframe|<script|<img|invalid\.local|file:\/\/|run\(|#ff1155/);
  for (const value of [
    "callback()",
    "{}",
    JSON.stringify(data) + ".map(run)",
    JSON.stringify({ diagram: Array(33).fill(data.diagram[0]) })
  ]) {
    const result = render(deck + "<script>const FRAMES=" + value + ";</script>");
    expect(result).toContain("Last page");
    expect(result).not.toContain("zc-static-sequence");
  }
});
