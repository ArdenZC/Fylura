import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { staticPage } from "../src/views/fileLibrary/preview/staticPage";
import { staticIllustration } from "../src/views/fileLibrary/preview/staticIllustration";

function render(source: string) {
  return renderToStaticMarkup(staticPage(source).content);
}

it("rebuilds a scalable inline diagram with searchable labels and explicit geometry", () => {
  const html = render(
    '<svg viewBox="-8 0 240 96" aria-label="A &amp; B"><g stroke="#458" stroke-width="1.5">' +
    '<rect x="4" y="6" rx="3" width="42" height="24" fill="#fafafa"/>' +
    '<circle cx="72" cy="18" r="10"/><ellipse cx="108" cy="18" rx="8" ry="4"/>' +
    '<line x1="46" y1="18" x2="62" y2="18"/><path fill="none" d="M46 36H66L62,40Z"/>' +
    '<polygon points="2,4 5,8 2,9"/><polyline points="20,40 30,50"/>' +
    '<text x="20" y="22" text-anchor="middle" font-size="14" font-weight="700">' +
    'A &amp; B<tspan x="60">节点</tspan></text></g></svg>'
  );
  expect(html).toContain('viewBox="-8 0 240 96"');
  expect(html).toContain("max-width:100%");
  expect(html).toContain("<title>A &amp; B</title>");
  expect(html).not.toContain("aria-label=");
  expect(html).toContain('stroke-width="1.5"');
  expect(html).toContain('d="M 46 36 H 66 L 62 40 Z"');
  expect(html).toContain('points="2 4 5 8 2 9"');
  for (const tag of ["rect", "circle", "ellipse", "line", "polygon", "polyline", "text"])
    expect(html).toContain("<" + tag + " ");
  expect(html).toContain('font-weight="700"');
  expect(html).toContain('text-anchor="middle"');
  expect(html).toContain('A &amp; B<tspan x="60">节点</tspan>');
});

it("drops source attributes, paint servers, active content and unsupported subtrees", () => {
  const html = render(
    '<svg id="source" class="foreign" onload="fire()" style="opacity:0">' +
    '<style>p {color:red}</style><script>fire()</script><image href="file:///local"/>' +
    '<foreignObject><p>private</p></foreignObject><a href="https://example.invalid"><text>link</text></a>' +
    '<defs><rect width="9" height="9"/></defs><use href="#source"/>' +
    '<circle r="5" fill="url(#source)" stroke="var(--x)" onclick="fire()" filter="url(https://example.invalid)">' +
    '<animate attributeName="r" to="9"/></circle>' +
    '<text x="4" style="font-family:foreign" onfocus="fire()">&lt;img&gt;</text></svg><p>After</p>'
  );
  expect(html).toContain('<circle r="5"');
  expect(html).toContain("&lt;img&gt;");
  expect(html).toContain("<p>After</p>");
  expect(html).not.toMatch(
    /source|foreign|fire\(|private|example\.invalid|file:|url\(|var\(|opacity|<rect|<use|<a[ >]|<image|<animate|<script|<style|<img|>link</i
  );
});

it("omits unsupported or empty drawings and never treats a shape as the SVG root", () => {
  const html = render(
    '<svg><g><use href="#item"/><script>nothing()</script></g></svg>' +
    '<svg><image href="data:image/png;base64,AA=="/></svg><svg><g/></svg><svg><text>    </text><line/></svg>' +
    '<path d="M0 0L5 5"></path><text>Outside</text>'
  );
  expect(html).not.toMatch(/<svg|<path|<text|<use|nothing|base64/);
  expect(staticIllustration({ tag: "circle", attrs: { r: "2" }, children: [] }, 1)).toBeNull();
});

it("resolves relative segments and rejects malformed, excessive or out-of-bounds geometry", () => {
  const invalid = [
    "M0 0L3", "M0 0A1 1 0 9 0 5 6", "M1 1l3 4url(#ref)", "M0 0L2e20 4",
    "M31000 4h2000", "M0 0C0 0 1 90000 2 2", "M0 0" + "L1 1".repeat(1000)
  ];
  const html = render(
    '<svg><path d="m2 4l5-1h2v3q1 2 4 6a3 3 0 0 1 2 4z"/>' +
    invalid.map(d => '<path d="' + d + '"/>').join("") +
    '<polygon points="1,2 3,4 5"/><rect width="999999" height="10"/><circle r="-1"/></svg>' +
    '<svg><circle r="8" cx="9999999"/><line x1="4" x2="400000"/><text y="1em">bad y</text></svg>' +
    '<svg viewBox="1 2 1 0"><text>bad view</text></svg>'
  );
  expect(html.match(/<path /g)).toHaveLength(1);
  expect(html).toContain('d="M 2 4 L 7 3 H 9 V 6 Q 10 8 13 12 A 3 3 0 0 1 15 16 Z"');
  expect(html).not.toMatch(/<polygon|<rect|<circle|<line|bad view|bad y/);
});

it("bounds nesting, label length and drawing work without consuming the next paragraph", () => {
  const html = render(
    "<svg>" + "<g>".repeat(20) + "<text>deep</text>" + "</g>".repeat(20) +
    "<text>" + "a".repeat(1024) + "overflow</text>" +
    '<circle r="4"/>'.repeat(700) + "</svg><p>Still here</p>"
  );
  const count = html.match(/<circle /g)?.length ?? 0;
  expect(count).toBeGreaterThan(0);
  expect(count).toBeLessThanOrEqual(512);
  expect(html).not.toMatch(/deep|overflow/);
  expect(html).toContain("<p>Still here</p>");
});
