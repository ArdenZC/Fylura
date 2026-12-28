// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { makeTranslator } from "../src/i18n";
import { PageReader } from "../src/views/fileLibrary/preview/PageReader";
import { staticPage } from "../src/views/fileLibrary/preview/staticPage";
import { compatibleWave } from "../src/views/fileLibrary/preview/mediaSource";

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const props = {
  canZoom: true,
  canSearch: true,
  selectable: true,
  book: false,
  partial: false,
  zh: false,
  t: makeTranslator("en")
};
it("renders local HTML as inert elements with bounded CSS, never as a live page", () => {
  const source =
    '<html><head><base href="file:///"><style>.report h2 {color:#175047} @import "https://invalid.local";</style></head>' +
    '<body><section class="report" id="source"><h2 onclick="run()">Hello &amp; 大家</h2>' +
    '<script>run()</script><iframe src="https://invalid.local">other</iframe><a href="file:///tmp">link</a>' +
    '<img src="https://invalid.local" alt="Cover"><svg onload="run()"><use href="#icon"/></svg>' +
    '<div style="background:url(https://invalid.local); width:99%; position:fixed; color:var(--x)">Body</div>' +
    '<table><tbody><tr><td colspan="9000">value</td></tr></tbody></table></section></body></html>';
  const html = renderToStaticMarkup(<PageReader {...props} text={source} />);
  expect(html).toContain("Hello &amp; 大家");
  expect(html).toContain("color:#175047");
  expect(html).toContain("width:99%");
  expect(html).toMatch(/colSpan="64"/i);
  expect(html).not.toMatch(
    /<script|<iframe|<img|<use |url\(|invalid\.local|file:\/\/|onclick=|run\(\)|position:fixed|var\(--x\)/i
  );
  expect(html).not.toContain('id="source"');
  expect(html).toContain("Cover");
  expect(staticPage("<p>start</p>" + "<span>".repeat(200) + "deep").partial).toBe(true);
});
it("switches source and chapters without retaining the previous reader DOM", () => {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  try {
    const source = "<h1>Title</h1><script>literal()</script>";
    act(() => root.render(<PageReader key="page" {...props} text={source} />));
    expect(host.querySelector("h1")?.textContent).toBe("Title");
    expect(host.querySelector(".zc-preview-reader-tools")?.hasAttribute("hidden")).toBe(true);
    act(() => host.querySelector<HTMLButtonElement>(".zc-page-bar button")!.click());
    expect(host.querySelector("pre")?.textContent).toBe(source);
    expect(host.querySelector("script")).toBeNull();
    act(() => host.querySelector<HTMLButtonElement>(".zc-page-bar button")!.click());
    expect(host.querySelector("h1")?.textContent).toBe("Title");
    const book = JSON.stringify([
      { title: "First", html: "<p>One</p>" },
      { title: "Second", html: "<p>Two</p>" }
    ]);
    act(() => root.render(<PageReader key="book" {...props} book text={book} />));
    expect(host.querySelector(".zc-page-paper")?.textContent).toBe("One");
    act(() => host.querySelector<HTMLButtonElement>('[aria-label="Next chapter"]')!.click());
    expect(host.querySelector(".zc-page-paper")?.textContent).toBe("Two");
    expect(host.querySelector<HTMLButtonElement>('[aria-label="Next chapter"]')!.disabled).toBe(true);
    act(() => host.querySelector<HTMLButtonElement>('[aria-label="Previous chapter"]')!.click());
    expect(host.querySelector(".zc-page-paper")?.textContent).toBe("One");
  } finally {
    act(() => root.unmount());
    host.remove();
  }
});
it("never accepts non-WAVE bytes or stale compatibility requests", async () => {
  const binding = { previewId: "p", requestId: "r", sourceVersion: "one", assetToken: "track" };
  const cancel = new AbortController();
  const request = vi.fn(async () => ({ mediaType: "audio/wav", bytes: new Uint8Array(128) }));
  await expect(compatibleWave(binding, request, cancel.signal)).rejects.toThrow();
  cancel.abort();
  await expect(compatibleWave(binding, request, cancel.signal)).rejects.toThrow();
  expect(request).toHaveBeenCalledExactlyOnceWith(binding);
});

it("binds EPUB images to the session, rejects arbitrary paths and releases URLs", async () => {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const token = "preview-asset-12345678-abcd-1234-abcd-123456789abc";
  const book = JSON.stringify([
    {
      title: "Chapter",
      html: '<img alt="Cover" src="art/a.png"/><img src="file:///private"/><img src="bad"/>',
      images: { "art/a.png": [token, "image/png"], bad: ["untrusted", "image/png"] }
    }
  ]);
  const binding = { previewId: "book", requestId: "reading", sourceVersion: "1" };
  const request = vi.fn(async () => ({ mediaType: "image/png", bytes: new Uint8Array([10]) }));
  const create = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:page-illustration");
  const revoke = vi.spyOn(URL, "revokeObjectURL");
  try {
    await act(async () =>
      root.render(<PageReader {...props} book text={book} assets={{ ...binding, request }} />)
    );
    expect(request).toHaveBeenCalledExactlyOnceWith({ ...binding, assetToken: token });
    expect(host.querySelectorAll("img")).toHaveLength(1);
    expect(host.querySelector("img")?.getAttribute("src")).toBe("blob:page-illustration");
    act(() => root.render(null));
    expect(revoke).toHaveBeenCalledWith("blob:page-illustration");
  } finally {
    act(() => root.unmount());
    host.remove();
    create.mockRestore();
    revoke.mockRestore();
  }
});
it("keeps reading after a long malformed style block", () => {
  const broken = "<style>" + "x".repeat(32000) + "/*".repeat(80) + "</style><p>Visible</p>";
  expect(renderToStaticMarkup(staticPage(broken).content)).toContain("Visible");
});
