// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vitest";
import type { Translator } from "../src/types/ui";
import { PreviewReader } from "../src/views/fileLibrary/preview/PreviewReader";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

it("cycles literal matches across rendered blocks and restores the original text on clear", () => {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const t = ((key: string) => key) as Translator;
  try {
    act(() => root.render(
      <PreviewReader canSearch canZoom zh={false} t={t}>
        <p>one [A] 世界</p><strong>[a] two</strong>
      </PreviewReader>
    ));
    const input = host.querySelector("input")!;
    function search(query: string) {
      act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, query);
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
    }
    function enter(shiftKey = false, isComposing = false) {
      act(() => { input.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key: "Enter", shiftKey, isComposing })); });
    }
    search("[a]");
    expect(host.querySelector("mark")?.textContent).toBe("[A]");
    expect(host.querySelector('[role="status"]')?.textContent).toBe("1 / 2");
    enter(true);
    expect(host.querySelector("strong mark")?.textContent).toBe("[a]");
    enter();
    expect(host.querySelector("p mark")?.textContent).toBe("[A]");
    act(() => host.querySelector<HTMLButtonElement>('[aria-label="previewPdfZoomIn"]')!.click());
    expect(host.textContent).toContain("110%");
    search("世界");
    expect(host.querySelector("mark")?.textContent).toBe("世界");
    search("missing");
    expect(host.textContent).toContain("No matches");
    search("");
    expect(host.querySelector("mark")).toBeNull();
    expect(host.querySelector("p")?.textContent).toBe("one [A] 世界");
  } finally {
    act(() => root.unmount());
    host.remove();
  }
});
